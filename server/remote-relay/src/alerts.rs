#[cfg(test)]
mod tests;

use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use axum::body::Bytes;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use reqwest::header::{AUTHORIZATION, HeaderValue};
use reqwest::{StatusCode, Url};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::sync::{Notify, Semaphore};
use tokio::time::Instant;
use tracing::{info, warn};
use uuid::Uuid;

const PUSH_HOSTS: [&str; 5] = [
    "fcm.googleapis.com",
    "updates.push.services.mozilla.com",
    "push.services.mozilla.com",
    "web.push.apple.com",
    "notify.windows.com",
];
pub const MAX_ALERT_DEVICES: usize = 16;
pub const MAX_ARMED_PER_PC: usize = 64 * 1024;
const MAX_ARMED_TOTAL: usize = 64 * 1024 * 1024;
const MAX_WATCHED_PCS: usize = 16 * 1024;
const MAX_ENDPOINT: usize = 2048;
const MAX_VAPID: usize = 1024;
const MAX_BODY: usize = 4096;
const PUSHES_AT_ONCE: usize = 20;
const PUSH_TIMEOUT: Duration = Duration::from_secs(10);
const PUSH_TTL_SECS: &str = "86400";
const BYE_HOLDS: Duration = Duration::from_secs(120);
const REMEMBERED: Duration = Duration::from_secs(24 * 3600);
const OUTAGE_MIN_DROPS: usize = 5;
const OUTAGE_SHARE_PCT: usize = 30;

#[derive(Clone, Copy, Debug)]
pub struct AlertTimes {
    pub lost: Duration,
    pub goodbye: Duration,
    pub gap: Duration,
    pub outage_window: Duration,
    pub outage_wait: Duration,
    pub retries: [Duration; 2],
}

impl Default for AlertTimes {
    fn default() -> Self {
        Self {
            lost: Duration::from_secs(180),
            goodbye: Duration::from_secs(20),
            gap: Duration::from_secs(600),
            outage_window: Duration::from_secs(60),
            outage_wait: Duration::from_secs(600),
            retries: [Duration::from_secs(5), Duration::from_secs(30)],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Goodbye {
    Off,
    Restart,
    Sleep,
}

#[derive(Deserialize)]
pub struct ArmItem {
    endpoint: String,
    vapid: String,
    bodies: ArmBodies,
}

#[derive(Deserialize)]
struct ArmBodies {
    lost: String,
    restart: String,
    sleep: String,
}

#[derive(Clone)]
struct Sealed {
    endpoint: Url,
    vapid: HeaderValue,
    lost: Bytes,
    restart: Bytes,
    sleep: Bytes,
}

impl Sealed {
    fn of(item: ArmItem) -> Option<Self> {
        if item.endpoint.len() > MAX_ENDPOINT || item.vapid.len() > MAX_VAPID || !item.vapid.starts_with("vapid t=") {
            return None;
        }
        let endpoint = Url::parse(&item.endpoint).ok().filter(is_push_service)?;
        let mut vapid = HeaderValue::from_str(&item.vapid).ok()?;
        vapid.set_sensitive(true);
        let body =
            |raw: &str| URL_SAFE_NO_PAD.decode(raw).ok().filter(|b| (1..=MAX_BODY).contains(&b.len())).map(Bytes::from);
        Some(Self {
            endpoint,
            vapid,
            lost: body(&item.bodies.lost)?,
            restart: body(&item.bodies.restart)?,
            sleep: body(&item.bodies.sleep)?,
        })
    }

    fn size(&self) -> usize {
        self.endpoint.as_str().len() + self.vapid.len() + self.lost.len() + self.restart.len() + self.sleep.len()
    }

    fn body(&self, last_word: Option<Goodbye>) -> Bytes {
        match last_word {
            Some(Goodbye::Restart) => self.restart.clone(),
            Some(Goodbye::Sleep) => self.sleep.clone(),
            Some(Goodbye::Off) | None => self.lost.clone(),
        }
    }
}

fn is_push_service(u: &Url) -> bool {
    u.scheme() == "https"
        && u.port().is_none()
        && u.username().is_empty()
        && u.password().is_none()
        && u.host_str().is_some_and(|h| {
            PUSH_HOSTS.iter().any(|d| h == *d || h.strip_suffix(d).is_some_and(|rest| rest.ends_with('.')))
        })
}

struct Drop {
    at: Instant,
    due: Instant,
    last_word: Option<Goodbye>,
}

#[derive(Clone, Copy, Debug)]
pub struct AlertCaps {
    pub per_ip: usize,
    pub per_site: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct Source {
    pub ip: IpAddr,
    pub site: IpAddr,
}

#[derive(Default)]
struct Watch {
    from: Option<Source>,
    armed: Vec<Sealed>,
    bytes: usize,
    bye: Option<(Goodbye, Instant)>,
    dropped: Option<Drop>,
    last_alert: Option<Instant>,
    offline_since: Option<Instant>,
}

impl Watch {
    fn busy(&self, gap: Duration, now: Instant) -> bool {
        !self.armed.is_empty() || self.last_alert.is_some_and(|last| now.duration_since(last) < gap)
    }
}

struct Fired {
    pc_id: Uuid,
    last_word: Option<Goodbye>,
    to: Vec<Sealed>,
}

struct Book {
    times: AlertTimes,
    caps: AlertCaps,
    pcs: HashMap<Uuid, Watch>,
    bytes: usize,
    silent_drops: VecDeque<(Instant, Uuid)>,
}

impl Book {
    fn new(times: AlertTimes, caps: AlertCaps) -> Self {
        Self { times, caps, pcs: HashMap::new(), bytes: 0, silent_drops: VecDeque::new() }
    }

    fn disarm(&mut self, pc_id: Uuid) {
        if let Some(w) = self.pcs.get_mut(&pc_id) {
            self.bytes -= std::mem::take(&mut w.bytes);
            w.armed.clear();
            w.dropped = None;
        }
    }

    fn has_place(&mut self, pc_id: Uuid, from: Source, now: Instant) -> bool {
        let gap = self.times.gap;
        let (mut same_ip, mut same_site) = (0, 0);
        for other in self.pcs.iter().filter(|(id, w)| **id != pc_id && w.busy(gap, now)).filter_map(|(_, w)| w.from) {
            same_ip += usize::from(other.ip == from.ip);
            same_site += usize::from(other.site == from.site);
        }
        if same_ip >= self.caps.per_ip || same_site >= self.caps.per_site {
            return false;
        }
        if self.pcs.len() >= MAX_WATCHED_PCS && !self.pcs.contains_key(&pc_id) {
            self.pcs.retain(|_, w| w.busy(gap, now));
        }
        self.pcs.len() < MAX_WATCHED_PCS || self.pcs.contains_key(&pc_id)
    }

    fn arm(&mut self, pc_id: Uuid, from: Source, first: bool, items: Vec<Sealed>, now: Instant) -> bool {
        if first {
            self.disarm(pc_id);
        }
        if !self.has_place(pc_id, from, now) {
            return false;
        }
        let w = self.pcs.entry(pc_id).or_default();
        w.from = Some(from);
        let room = MAX_ALERT_DEVICES.saturating_sub(w.armed.len());
        let items: Vec<Sealed> = items.into_iter().take(room).collect();
        let bytes: usize = items.iter().map(Sealed::size).sum();
        if w.bytes + bytes > MAX_ARMED_PER_PC || self.bytes + bytes > MAX_ARMED_TOTAL {
            return false;
        }
        w.bytes += bytes;
        self.bytes += bytes;
        w.armed.extend(items);
        true
    }

    fn bye(&mut self, pc_id: Uuid, why: Goodbye, now: Instant) {
        if why == Goodbye::Off {
            self.disarm(pc_id);
        } else if let Some(w) = self.pcs.get_mut(&pc_id) {
            w.bye = Some((why, now));
        }
    }

    fn back(&mut self, pc_id: Uuid, now: Instant) -> Option<Duration> {
        self.disarm(pc_id);
        let w = self.pcs.get_mut(&pc_id)?;
        w.bye = None;
        w.offline_since.take().map(|since| now.duration_since(since))
    }

    fn dropped(&mut self, pc_id: Uuid, now: Instant) {
        let times = self.times;
        let Some(w) = self.pcs.get_mut(&pc_id).filter(|w| !w.armed.is_empty()) else { return };
        let last_word = w.bye.take().filter(|(_, said)| now.duration_since(*said) < BYE_HOLDS).map(|(why, _)| why);
        let wait = if last_word.is_some() { times.goodbye } else { times.lost };
        let due = w.last_alert.map_or(now + wait, |last| (now + wait).max(last + times.gap));
        w.dropped = Some(Drop { at: now, due, last_word });
        if last_word.is_none() {
            self.silent_drops.push_back((now, pc_id));
        }
        self.suspect_own_network(now);
    }

    fn suspect_own_network(&mut self, now: Instant) {
        while self.silent_drops.front().is_some_and(|(at, _)| now.duration_since(*at) > self.times.outage_window) {
            self.silent_drops.pop_front();
        }
        let mut gone: Vec<Uuid> = self.silent_drops.iter().map(|(_, id)| *id).collect();
        gone.sort_unstable();
        gone.dedup();
        if gone.len() <= OUTAGE_MIN_DROPS {
            return;
        }
        let armed = self.pcs.values().filter(|w| !w.armed.is_empty()).count();
        if gone.len() * 100 <= armed * OUTAGE_SHARE_PCT {
            return;
        }
        for d in self.pcs.values_mut().filter_map(|w| w.dropped.as_mut()) {
            d.due = d.due.max(d.at + self.times.outage_wait);
        }
    }

    fn next_due(&self) -> Option<Instant> {
        self.pcs.values().filter_map(|w| w.dropped.as_ref()).map(|d| d.due).min()
    }

    fn fire(&mut self, now: Instant, online: impl Fn(Uuid) -> bool) -> Vec<Fired> {
        let mut fired = Vec::new();
        for (&pc_id, w) in &mut self.pcs {
            let Some(d) = w.dropped.take_if(|d| d.due <= now) else { continue };
            if online(pc_id) {
                continue;
            }
            w.bytes = 0;
            w.last_alert = Some(now);
            w.offline_since = Some(d.at);
            fired.push(Fired { pc_id, last_word: d.last_word, to: std::mem::take(&mut w.armed) });
        }
        fired
    }

    fn delivered(&mut self, sealed: &Sealed) {
        self.bytes -= sealed.size();
    }

    fn still_gone(&self, pc_id: Uuid) -> bool {
        self.pcs.get(&pc_id).is_some_and(|w| w.offline_since.is_some())
    }

    fn sweep(&mut self, now: Instant) {
        let gap = self.times.gap;
        self.pcs.retain(|_, w| {
            w.offline_since.take_if(|since| now.duration_since(*since) > REMEMBERED);
            let busy = w.busy(gap, now);
            w.from.take_if(|_| !busy);
            w.offline_since.is_some() || busy
        });
    }
}

pub(crate) struct Alerts {
    book: Mutex<Book>,
    changed: Notify,
    client: Option<reqwest::Client>,
    slots: Semaphore,
    push_through: Option<SocketAddr>,
}

impl Alerts {
    pub fn new(times: AlertTimes, caps: AlertCaps, push_through: Option<SocketAddr>) -> Self {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .timeout(PUSH_TIMEOUT)
            .build();
        Self {
            book: Mutex::new(Book::new(times, caps)),
            changed: Notify::new(),
            client: client.inspect_err(|e| warn!("offline alerts are off, no HTTPS client: {e}")).ok(),
            slots: Semaphore::new(PUSHES_AT_ONCE),
            push_through,
        }
    }

    fn book(&self) -> MutexGuard<'_, Book> {
        self.book.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn supported(&self) -> bool {
        self.client.is_some()
    }

    pub fn arm(&self, pc_id: Uuid, from: Source, first: bool, items: Vec<serde_json::Value>) -> bool {
        let sealed = items.into_iter().filter_map(|v| Sealed::of(serde_json::from_value(v).ok()?)).collect();
        self.supported() && self.book().arm(pc_id, from, first, sealed, Instant::now())
    }

    pub fn disarm(&self, pc_id: Uuid) {
        self.book().disarm(pc_id);
    }

    pub fn bye(&self, pc_id: Uuid, why: Goodbye) {
        self.book().bye(pc_id, why, Instant::now());
    }

    pub fn back(&self, pc_id: Uuid) -> Option<Duration> {
        self.book().back(pc_id, Instant::now())
    }

    pub fn dropped(&self, pc_id: Uuid) {
        self.book().dropped(pc_id, Instant::now());
        self.changed.notify_one();
    }

    pub fn sweep(&self) {
        self.book().sweep(Instant::now());
    }

    pub fn armed(&self) -> (usize, usize) {
        let book = self.book();
        (book.pcs.values().filter(|w| !w.armed.is_empty()).count(), book.bytes)
    }

    pub async fn run(self: Arc<Self>, online: impl Fn(Uuid) -> bool) {
        loop {
            let due = self.book().next_due();
            tokio::select! {
                () = self.changed.notified() => {}
                () = tokio::time::sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => {
                    let fired = self.book().fire(Instant::now(), &online);
                    for Fired { pc_id, last_word, to } in fired {
                        info!(devices = to.len(), ?last_word, "a PC went offline; alerting its devices");
                        let topic = topic_of(pc_id);
                        for sealed in to {
                            let (alerts, topic) = (self.clone(), topic.clone());
                            tokio::spawn(async move {
                                alerts.deliver(pc_id, &sealed, last_word, &topic).await;
                                alerts.book().delivered(&sealed);
                            });
                        }
                    }
                }
            }
        }
    }

    async fn deliver(&self, pc_id: Uuid, sealed: &Sealed, last_word: Option<Goodbye>, topic: &str) {
        let Some(client) = &self.client else { return };
        let retries = self.book().times.retries;
        for wait in std::iter::once(Duration::ZERO).chain(retries) {
            tokio::time::sleep(wait).await;
            let Ok(_slot) = self.slots.acquire().await else { return };
            if !self.book().still_gone(pc_id) || self.post(client, sealed, last_word, topic).await {
                return;
            }
        }
        info!("an offline alert was given up after {} tries", retries.len() + 1);
    }

    async fn post(&self, client: &reqwest::Client, sealed: &Sealed, last_word: Option<Goodbye>, topic: &str) -> bool {
        let sent = client
            .post(self.address(&sealed.endpoint))
            .header("Content-Encoding", "aes128gcm")
            .header("Content-Type", "application/octet-stream")
            .header("TTL", PUSH_TTL_SECS)
            .header("Urgency", "high")
            .header("Topic", topic)
            .header(AUTHORIZATION, sealed.vapid.clone())
            .body(sealed.body(last_word))
            .send()
            .await;
        match sent.map(|r| r.status()) {
            Ok(status) if status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error() => {
                info!("push service answered HTTP {}", status.as_u16());
                false
            }
            Ok(status) => {
                if !status.is_success() {
                    info!("push service refused an alert: HTTP {}", status.as_u16());
                }
                true
            }
            Err(e) => {
                info!("push service unreachable: {}", e.without_url());
                false
            }
        }
    }

    fn address(&self, endpoint: &Url) -> Url {
        self.push_through
            .and_then(|addr| Url::parse(&format!("http://{addr}{}", endpoint.path())).ok())
            .unwrap_or_else(|| endpoint.clone())
    }
}

pub fn topic_of(pc_id: Uuid) -> String {
    let mut topic = URL_SAFE_NO_PAD.encode(Sha256::digest(pc_id.to_string().as_bytes()));
    topic.truncate(32);
    topic
}
