mod admission;
mod alerts;
mod config;
mod connection;
mod outbox;
mod pairing;
mod plus;
mod protocol;
mod rate_limit;
mod registration;
mod server;
mod subscriptions;

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use alerts::{AlertCaps, Alerts};
pub use alerts::{AlertTimes, MAX_ALERT_DEVICES, topic_of};
use dashmap::DashMap;
use outbox::{Meter, Queued, Ranked, Streams};
use pairing::room_closed;
pub use plus::{PlusConfig, PlusKey, Standing, Tier, parse_plus_keys};
use rate_limit::{Bucket, Decay};
use tokio::sync::{Notify, mpsc};
use uuid::Uuid;

pub use config::{RateLimit, RelayConfig, parse_origins};
pub use protocol::{pc_id_for_secret_hash, sha256_hex};
pub use server::{router, serve, spawn_alerts};

pub const MIN_PROTO: u32 = 2;
pub const MAX_PC_FRAME: usize = 256 * 1024;
pub const MAX_VIEWER_FRAME: usize = 64 * 1024;
pub const MAX_TEXT_FRAME: usize = 32 * 1024;
pub const MAX_WS_MESSAGE: usize = MAX_PC_FRAME + 1024;
pub const MAX_SUBSCRIPTIONS: usize = 16;
pub const MAX_VIEWERS_PER_PC: usize = 16;
pub const MAX_SOCKETS_PER_TOKEN: usize = 3;
pub const MAX_TOKENS_PER_PC: usize = 64;
pub const PAIR_TTL: Duration = Duration::from_secs(120);
pub const PAIR_CONFIRM: Duration = Duration::from_secs(60);
pub const MAX_PAIR_DATA: usize = 8 * 1024;
pub const BIN_VERSION: u8 = 0x01;

const PAIR_RATE_WINDOW: Duration = Duration::from_secs(60);
const MANUAL_MISS_WINDOW: Duration = Duration::from_secs(60);
pub const MANUAL_MISS_MAX: u32 = 600;
pub const MANUAL_MISS_SHARE: u32 = 16;
const IP_SLOT_COOLDOWN: Duration = Duration::from_secs(60);

#[derive(Clone)]
pub struct RelayState {
    config: Arc<RelayConfig>,
    pcs: Arc<DashMap<Uuid, PcEntry>>,
    viewers: Arc<DashMap<Uuid, ViewerEntry>>,
    subscribers: Arc<DashMap<Uuid, HashSet<Uuid>>>,
    pair_rooms: Arc<DashMap<String, PairRoom>>,
    manual_codes: Arc<DashMap<String, CodeOwner>>,
    pair_rate: Arc<DashMap<IpAddr, (Instant, u32)>>,
    pair_rate_v6_48: Arc<DashMap<IpAddr, (Instant, u32)>>,
    manual_misses: Arc<Mutex<(Instant, u32)>>,
    manual_misses_by_net: Arc<DashMap<IpAddr, (Instant, u32)>>,
    connections: Arc<AtomicUsize>,
    address_slots: Arc<DashMap<AddressKey, Arc<Group>>>,
    admission: Arc<Mutex<Option<Instant>>>,
    free_slots: Arc<Mutex<()>>,
    shedder: Arc<Shedder>,
    queued_bytes: Arc<AtomicUsize>,
    control_bytes: Arc<AtomicUsize>,
    warned_untrusted_proxy: Arc<AtomicBool>,
    alerts: Arc<Alerts>,
}

type AddressKey = (IpAddr, u8);

struct PcEntry {
    conn_id: Uuid,
    secret_hash: String,
    allowed_tokens: HashSet<String>,
    outbox: Outbox,
    attached_viewers: HashMap<Uuid, Attached>,
    free: bool,
}

struct Attached {
    token_hash: String,
    since: Instant,
}

struct ViewerEntry {
    outbox: Outbox,
    subscriptions: HashMap<Uuid, Subscription>,
    refused_since: HashMap<Uuid, Instant>,
}

#[derive(Clone)]
struct Subscription {
    device_id: Uuid,
    token_hash: String,
    since: Instant,
    kicked: bool,
    restart: bool,
}

struct PairRoom {
    pc_id: Uuid,
    pc_conn_id: Uuid,
    manual_code: Option<String>,
    opened: Instant,
    expires_at: Instant,
    viewer_id: Option<Uuid>,
    joins: u8,
}

struct Group {
    conns: AtomicUsize,
    queued: AtomicUsize,
    rate: Mutex<Inflow>,
    slot: Mutex<Slot>,
}

struct Slot {
    connects: Bucket,
    tried: Decay,
    newcomers: Decay,
    last_seen: Instant,
    last_evicted: Option<Instant>,
}

impl Group {
    fn conns(&self) -> usize {
        self.conns.load(Ordering::Acquire)
    }

    fn slot(&self) -> MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn rate(&self) -> MutexGuard<'_, Inflow> {
        self.rate.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn swapped_within(&self, window: Duration, now: Instant) -> bool {
        self.slot().last_evicted.is_some_and(|t| now.duration_since(t) < window)
    }
}

struct CodeOwner {
    pair_id: String,
    pc_id: Uuid,
}

impl Default for RelayState {
    fn default() -> Self {
        Self::with_config(RelayConfig::default())
    }
}

impl RelayState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_config(config: RelayConfig) -> Self {
        let caps = AlertCaps { per_ip: config.max_connections_per_ip, per_site: config.max_connections_per_site };
        Self {
            alerts: Arc::new(Alerts::new(config.alert_times, caps, config.push_through)),
            config: Arc::new(config),
            pcs: Arc::default(),
            viewers: Arc::default(),
            subscribers: Arc::default(),
            pair_rooms: Arc::default(),
            manual_codes: Arc::default(),
            pair_rate: Arc::default(),
            pair_rate_v6_48: Arc::default(),
            manual_misses: Arc::new(Mutex::new((Instant::now(), 0))),
            manual_misses_by_net: Arc::default(),
            connections: Arc::default(),
            address_slots: Arc::default(),
            admission: Arc::default(),
            free_slots: Arc::default(),
            shedder: Arc::default(),
            queued_bytes: Arc::default(),
            control_bytes: Arc::default(),
            warned_untrusted_proxy: Arc::default(),
        }
    }

    pub fn stats(&self) -> (usize, usize, usize) {
        (self.pcs.len(), self.viewers.len(), self.pair_rooms.len())
    }

    pub fn queued_bytes(&self) -> usize {
        self.queued_bytes.load(Ordering::Acquire)
    }

    pub fn control_bytes(&self) -> usize {
        self.control_bytes.load(Ordering::Acquire)
    }

    pub fn connections(&self) -> usize {
        self.connections.load(Ordering::Acquire)
    }

    pub fn armed(&self) -> (usize, usize) {
        self.alerts.armed()
    }

    pub fn sweep_expired(&self) {
        self.alerts.sweep();
        let now = Instant::now();
        let expired: Vec<String> =
            self.pair_rooms.iter().filter(|r| r.expires_at <= now).map(|r| r.key().clone()).collect();
        for pair_id in expired {
            if let Some((_, room)) = self.pair_rooms.remove_if(&pair_id, |_, r| r.expires_at <= now) {
                room_closed(self, &pair_id, room);
            }
        }
        self.pair_rate.retain(|_, (since, _)| now.duration_since(*since) < PAIR_RATE_WINDOW);
        self.manual_misses_by_net.retain(|_, (since, _)| now.duration_since(*since) < MANUAL_MISS_WINDOW);
        self.pair_rate_v6_48.retain(|_, (since, _)| now.duration_since(*since) < PAIR_RATE_WINDOW);
        self.address_slots.retain(|_, g| g.conns() > 0 || now.duration_since(g.slot().last_seen) < IP_SLOT_COOLDOWN);
    }
}

struct Seat {
    connections: Arc<AtomicUsize>,
    groups: Vec<Arc<Group>>,
    released: AtomicBool,
}

impl Seat {
    fn release(&self) {
        if self.released.swap(true, Ordering::AcqRel) {
            return;
        }
        let now = Instant::now();
        let mut child_closed = false;
        for group in &self.groups {
            if child_closed {
                let mut rate = group.rate();
                rate.children = rate.children.saturating_sub(1);
            }
            group.slot().last_seen = now;
            child_closed = group.conns.fetch_sub(1, Ordering::AcqRel) == 1;
        }
        self.connections.fetch_sub(1, Ordering::AcqRel);
    }
}

struct ConnGuard {
    seat: Arc<Seat>,
    ip: IpAddr,
    prefix: Option<IpAddr>,
    net: IpAddr,
}

impl Drop for ConnGuard {
    fn drop(&mut self) {
        self.seat.release();
    }
}

#[derive(Default)]
struct Shedder {
    queues: DashMap<Uuid, Arc<Lanes>>,
    ranking: Mutex<Option<(Instant, Ranked)>>,
    unranked: Arc<AtomicBool>,
}

struct Lanes {
    streams: Mutex<Streams<Queued>>,
    sheddable: AtomicUsize,
    ready: Notify,
    purpose: Notify,
    meter: Arc<Meter>,
    killed: AtomicBool,
    stop: Notify,
    seat: Arc<Seat>,
    opened: Instant,
    heard: AtomicU64,
    unranked: Arc<AtomicBool>,
}

#[derive(Clone)]
struct Outbox {
    tx: mpsc::UnboundedSender<Queued>,
    lanes: Arc<Lanes>,
    shedder: Arc<Shedder>,
}

struct Inflow {
    bucket: Bucket,
    recent: Decay,
    children: usize,
}

#[derive(Clone, Copy)]
enum Role {
    Unregistered,
    Pc { pc_id: Uuid },
    Viewer,
}

#[derive(PartialEq, Eq)]
enum Flow {
    Continue,
    Close,
}

struct Conn {
    id: Uuid,
    role: Role,
    outbox: Outbox,
    ip: IpAddr,
    prefix: Option<IpAddr>,
    net: IpAddr,
    bucket: Bucket,
    groups: Vec<Arc<Group>>,
    control: Bucket,
    last_rate_err: Option<Instant>,
    misroutes: (Instant, u32),
    open_pair: Option<String>,
    joined_rooms: HashSet<String>,
    paid_until: Option<u64>,
    tier: Option<Tier>,
    said_off: bool,
}
