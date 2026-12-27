use std::net::{IpAddr, Ipv6Addr};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::http::StatusCode;

use super::config::RateLimit;
use super::rate_limit::{Bucket, Decay, connects_spent};
use super::{AddressKey, ConnGuard, Group, Inflow, Lanes, RelayState, Seat, Slot};

pub(super) const SLOTS_PER_CONNECTION: usize = 16;
const PRUNE_GAP: Duration = Duration::from_secs(1);

pub(super) struct AddressLevel {
    pub(super) key: AddressKey,
    pub(super) max_conns: usize,
    pub(super) rate_scale: f64,
}

impl RelayState {
    pub(super) fn address_levels(&self, ip: IpAddr) -> Vec<AddressLevel> {
        let cfg = &self.config;
        let level = |key, max_conns, rate_scale| AddressLevel { key, max_conns, rate_scale };
        match ip.to_canonical() {
            IpAddr::V4(v4) => vec![
                level((IpAddr::V4(v4), 32), cfg.max_connections_per_ip, 1.0),
                level(v4_prefix(v4, 24), cfg.max_connections_per_site, 4.0),
            ],
            IpAddr::V6(v6) => vec![
                level((v6_prefix(v6, 64), 64), cfg.max_connections_per_ip, 1.0),
                level((v6_prefix(v6, 56), 56), cfg.max_connections_per_v6_56, 2.0),
                level((v6_prefix(v6, 48), 48), cfg.max_connections_per_site, 4.0),
                level((v6_prefix(v6, 32), 32), cfg.max_connections_per_v6_32, 8.0),
            ],
        }
    }

    pub(super) fn new_group(&self, level: &AddressLevel) -> Group {
        let connect_scale = (level.max_conns as f64 / self.config.max_connections_per_ip.max(1) as f64).max(1.0);
        let connect = self.config.connect_rate;
        Group {
            conns: AtomicUsize::new(0),
            queued: AtomicUsize::new(0),
            rate: Mutex::new(Inflow::new(scaled(self.config.ip_rate, level.rate_scale))),
            slot: Mutex::new(Slot {
                connects: Bucket::new(RateLimit {
                    msgs_per_sec: connect.msgs_per_sec * connect_scale,
                    burst_msgs: connect.burst_msgs * connect_scale,
                    ..connect
                }),
                tried: Decay::default(),
                newcomers: Decay::default(),
                last_seen: Instant::now(),
                last_evicted: None,
            }),
        }
    }

    pub(super) fn admit(&self, ip: IpAddr) -> Result<ConnGuard, StatusCode> {
        let levels = self.address_levels(ip);
        let now = Instant::now();
        let mut pruned = self.admission.lock().unwrap_or_else(PoisonError::into_inner);
        let known: Vec<Option<Arc<Group>>> =
            levels.iter().map(|l| self.address_slots.get(&l.key).map(|g| g.clone())).collect();
        if connects_spent(&known, now) {
            return Err(StatusCode::TOO_MANY_REQUESTS);
        }
        if known.iter().any(Option::is_none) && !self.room_for_groups(&mut pruned, now) {
            return Err(StatusCode::SERVICE_UNAVAILABLE);
        }
        let groups: Vec<Arc<Group>> = levels
            .iter()
            .enumerate()
            .map(|(depth, level)| {
                let group =
                    self.address_slots.entry(level.key).or_insert_with(|| Arc::new(self.new_group(level))).clone();
                let mut slot = group.slot();
                slot.last_seen = now;
                slot.connects.take_at(0, now);
                slot.tried.add(1.0, now);
                if depth > 0 && known[depth - 1].is_none() {
                    slot.newcomers.add(1.0, now);
                }
                drop(slot);
                group
            })
            .collect();
        let full = (0..levels.len()).find(|&depth| groups[depth].conns() >= levels[depth].max_conns);
        let seated = match full {
            Some(0) => self.replace_silent(&groups),
            Some(depth) => self.trim_for(&groups, Some(depth), now),
            None if self.connections() >= self.config.max_connections => {
                if !self.trim_for(&groups, None, now) {
                    return Err(StatusCode::SERVICE_UNAVAILABLE);
                }
                true
            }
            None => true,
        };
        if !seated {
            return Err(StatusCode::TOO_MANY_REQUESTS);
        }
        self.connections.fetch_add(1, Ordering::AcqRel);
        let mut child_opened = false;
        for group in &groups {
            if child_opened {
                group.rate().children += 1;
            }
            child_opened = group.conns.fetch_add(1, Ordering::AcqRel) == 0;
        }
        let seat = Arc::new(Seat { connections: self.connections.clone(), groups, released: AtomicBool::new(false) });
        Ok(ConnGuard { seat, ip: ip_bucket(ip), prefix: v6_prefix_48(ip), net: network_of(ip) })
    }

    fn room_for_groups(&self, pruned: &mut Option<Instant>, now: Instant) -> bool {
        let max = self.config.max_connections.saturating_mul(SLOTS_PER_CONNECTION);
        if self.address_slots.len() < max {
            return true;
        }
        if pruned.is_some_and(|t| now.duration_since(t) < PRUNE_GAP) {
            return false;
        }
        *pruned = Some(now);
        self.address_slots.retain(|_, g| g.conns() > 0);
        self.address_slots.len() < max
    }

    fn replace_silent(&self, mine: &[Arc<Group>]) -> bool {
        let dead_after = self.config.ping_interval + self.config.ping_interval / 5;
        let victim = self
            .shedder
            .queues
            .iter()
            .filter(|q| {
                !q.killed.load(Ordering::Acquire) && q.seat.groups.first().is_some_and(|g| Arc::ptr_eq(g, &mine[0]))
            })
            .map(|q| (q.silent_for(), q.clone()))
            .filter(|(silent, _)| *silent >= dead_after)
            .max_by_key(|(silent, _)| *silent);
        victim.is_some_and(|(_, lanes)| {
            lanes.kill();
            true
        })
    }

    fn trim_for(&self, mine: &[Arc<Group>], scope: Option<usize>, now: Instant) -> bool {
        let window = self.config.eviction_interval;
        let mut best: Option<([usize; 4], Instant, Arc<Lanes>, usize)> = None;
        for entry in self.shedder.queues.iter() {
            let q = entry.value();
            let theirs = &q.seat.groups;
            if q.killed.load(Ordering::Acquire)
                || scope.is_some_and(|depth| theirs.len() != mine.len() || !Arc::ptr_eq(&theirs[depth], &mine[depth]))
            {
                continue;
            }
            let Some(at) = theirs.iter().rev().zip(mine.iter().rev()).position(|(t, m)| !Arc::ptr_eq(t, m)) else {
                continue;
            };
            let (their_group, my_group) = (&theirs[theirs.len() - 1 - at], &mine[mine.len() - 1 - at]);
            if their_group.conns() <= my_group.conns() + 1 || my_group.swapped_within(window, now) {
                continue;
            }
            let mut rank = [0; 4];
            for (r, g) in rank.iter_mut().zip(theirs.iter().rev()) {
                *r = g.conns();
            }
            if best.as_ref().is_none_or(|(r, opened, ..)| (rank, q.opened) > (*r, *opened)) {
                best = Some((rank, q.opened, q.clone(), at));
            }
        }
        let Some((_, _, victim, at)) = best else {
            return false;
        };
        victim.kill();
        mine[mine.len() - 1 - at].slot().last_evicted = Some(now);
        true
    }
}

fn scaled(rate: RateLimit, k: f64) -> RateLimit {
    let up = |x: f64| (x * k).min(f64::MAX);
    RateLimit {
        bytes_per_sec: up(rate.bytes_per_sec),
        burst_bytes: up(rate.burst_bytes),
        msgs_per_sec: up(rate.msgs_per_sec),
        burst_msgs: up(rate.burst_msgs),
    }
}

pub(super) fn network_of(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V4(v4) => v4_prefix(v4, 24).0,
        IpAddr::V6(v6) => v6_prefix(v6, 32),
    }
}

fn v4_prefix(v4: std::net::Ipv4Addr, bits: u8) -> (IpAddr, u8) {
    (IpAddr::V4(std::net::Ipv4Addr::from(u32::from(v4) & (!0u32 << (32 - u32::from(bits))))), bits)
}

pub fn ip_bucket(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) => v6_prefix(v6, 64),
        v4 => v4,
    }
}

fn v6_prefix(v6: Ipv6Addr, bits: u8) -> IpAddr {
    IpAddr::V6(Ipv6Addr::from(u128::from(v6) & (!0u128 << (128 - u32::from(bits)))))
}

pub(super) fn v6_prefix_48(ip: IpAddr) -> Option<IpAddr> {
    match ip.to_canonical() {
        IpAddr::V6(v6) => Some(v6_prefix(v6, 48)),
        IpAddr::V4(_) => None,
    }
}
