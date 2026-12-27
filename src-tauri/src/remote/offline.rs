use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Manager};
use uuid::Uuid;

use super::webpush::{self, Subscribed};
use super::{effective_pc_name, is_paused, plus};
use crate::App;
use crate::commands::now_ms;

const REARM_EVERY: Duration = Duration::from_secs(6 * 3600);
const RETRY_REFUSED: Duration = Duration::from_secs(60);
const MAX_DEVICES: usize = 16;
const MAX_MESSAGE: usize = 28 * 1024;
const OWN_SHUTDOWN_MS: i64 = 5 * 60_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Goodbye {
    Off,
    Restart,
    Sleep,
}

impl Goodbye {
    pub fn at_exit(windows_ends: bool, own_shutdown: Option<i64>, now: i64) -> Self {
        let planned_here = own_shutdown.is_some_and(|at| (now - at).abs() <= OWN_SHUTDOWN_MS);
        if windows_ends && !planned_here { Self::Restart } else { Self::Off }
    }

    pub fn message(self) -> Value {
        let why = match self {
            Self::Off => "off",
            Self::Restart => "restart",
            Self::Sleep => "sleep",
        };
        json!({ "t": "bye", "why": why })
    }
}

pub fn topic_of(pc_id: Uuid) -> String {
    let mut topic = URL_SAFE_NO_PAD.encode(Sha256::digest(pc_id.to_string().as_bytes()));
    topic.truncate(32);
    topic
}

pub struct Wanted {
    pc_id: Uuid,
    title: String,
    texts: [(&'static str, String); 3],
    devices: Vec<Subscribed>,
}

impl Wanted {
    pub fn now(app: &AppHandle, pc_id: Uuid) -> Option<Self> {
        let s = app.state::<App>();
        let remote = s.db.settings().ok()?.remote;
        if !remote.alerts || !remote.offline_alerts || is_paused(app) || !plus::unlocked(s.remote.plan()) {
            return None;
        }
        Self::of(pc_id, &effective_pc_name(&remote), webpush::subscribed(&s.db))
    }

    fn of(pc_id: Uuid, pc: &str, mut devices: Vec<Subscribed>) -> Option<Self> {
        devices.truncate(MAX_DEVICES);
        let texts = [
            ("lost", tr!("Lost contact with {pc}. It may have crashed or lost power or internet.", pc = pc)),
            ("restart", tr!("Windows is restarting, signing out or shutting down on {pc}.", pc = pc)),
            ("sleep", tr!("{pc} went to sleep.", pc = pc)),
        ];
        (!devices.is_empty()).then(|| Self { pc_id, title: webpush::title(pc), texts, devices })
    }

    fn fingerprint(&self) -> Vec<String> {
        self.devices.iter().map(|d| d.stored.clone()).chain(self.texts.iter().map(|(_, text)| text.clone())).collect()
    }

    fn item(&self, device: &Subscribed, now_s: u64) -> Option<Value> {
        let mut bodies = serde_json::Map::new();
        for (word, text) in &self.texts {
            let plain = json!({ "pc": self.pc_id, "title": self.title, "body": text }).to_string();
            bodies.insert((*word).to_owned(), URL_SAFE_NO_PAD.encode(device.target.seal(plain.as_bytes())?).into());
        }
        Some(json!({ "endpoint": device.target.endpoint(), "vapid": device.target.vapid(now_s), "bodies": bodies }))
    }

    fn messages(&self, now_s: u64) -> Vec<Value> {
        let mut parts: Vec<Vec<Value>> = vec![Vec::new()];
        let mut room = MAX_MESSAGE;
        for item in self.devices.iter().filter_map(|d| self.item(d, now_s)) {
            let size = item.to_string().len() + 1;
            if size > room {
                parts.push(Vec::new());
                room = MAX_MESSAGE;
            }
            room = room.saturating_sub(size);
            parts.last_mut().expect("starts with one part").push(item);
        }
        parts.into_iter().enumerate().map(|(i, items)| json!({ "t": "arm", "first": i == 0, "items": items })).collect()
    }
}

struct Held {
    fingerprint: Vec<String>,
    renew_at: Instant,
}

#[derive(Default)]
pub struct Arming {
    supported: bool,
    held: Option<Held>,
}

impl Arming {
    pub fn on(supported: bool) -> Self {
        Self { supported, held: None }
    }

    pub fn armed(&self) -> bool {
        self.held.is_some()
    }

    pub fn refused(&mut self, now: Instant) {
        if let Some(held) = &mut self.held {
            held.renew_at = now + RETRY_REFUSED;
        }
    }

    pub fn update(&mut self, wanted: Option<&Wanted>, now: Instant) -> Vec<Value> {
        if !self.supported {
            return Vec::new();
        }
        let Some(wanted) = wanted else {
            return self.held.take().map(|_| json!({ "t": "disarm" })).into_iter().collect();
        };
        let fingerprint = wanted.fingerprint();
        if self.held.as_ref().is_some_and(|h| h.fingerprint == fingerprint && now < h.renew_at) {
            return Vec::new();
        }
        self.held = Some(Held { fingerprint, renew_at: now + REARM_EVERY });
        wanted.messages(u64::try_from(now_ms() / 1000).unwrap_or_default())
    }
}

pub fn back_online(app: &AppHandle, pc_id: Uuid, pc_ready: &Value) {
    let Some(away_ms) = pc_ready.get("offlineForMs").and_then(Value::as_u64) else { return };
    let Ok(v) = app.state::<App>().db.settings() else { return };
    if v.remote.alerts && v.remote.offline_alerts {
        let line = tr!("{pc} is back online after {n} min.", pc = effective_pc_name(&v.remote), n = minutes(away_ms));
        webpush::tell_all(app, &line, &topic_of(pc_id));
    }
}

fn minutes(ms: u64) -> u64 {
    ms.saturating_add(30_000).checked_div(60_000).unwrap_or_default().max(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::webpush::PushSub;

    fn device(n: u8, endpoint_len: usize) -> Subscribed {
        let sub = PushSub {
            endpoint: format!("https://fcm.googleapis.com/wp/{n}{}", "x".repeat(endpoint_len)),
            p256dh: "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4".into(),
            auth: "BTBZMqHH6r4Tts7J_aSIgg".into(),
            vapid: URL_SAFE_NO_PAD.encode([7u8; 32]),
        };
        Subscribed::of(n.to_string(), serde_json::to_string(&sub).unwrap(), Default::default()).unwrap()
    }

    fn wanted(pc: &str, devices: u8, endpoint_len: usize) -> Option<Wanted> {
        Wanted::of(Uuid::from_bytes([1; 16]), pc, (0..devices).map(|n| device(n, endpoint_len)).collect())
    }

    #[test]
    fn only_a_shutdown_nobody_planned_here_is_a_restart() {
        let now = 10_000_000;
        assert_eq!(Goodbye::at_exit(false, None, now), Goodbye::Off, "quit or update");
        assert_eq!(Goodbye::at_exit(true, None, now), Goodbye::Restart);
        assert_eq!(Goodbye::at_exit(true, Some(now - 20_000), now), Goodbye::Off);
        assert_eq!(Goodbye::at_exit(true, Some(now + OWN_SHUTDOWN_MS), now), Goodbye::Off);
        assert_eq!(Goodbye::at_exit(true, Some(now + OWN_SHUTDOWN_MS + 1), now), Goodbye::Restart, "planned for later");
        assert_eq!(Goodbye::Restart.message(), json!({ "t": "bye", "why": "restart" }));
    }

    #[test]
    fn an_old_relay_is_never_armed() {
        let mut arming = Arming::on(false);
        assert!(arming.update(wanted("PC", 1, 0).as_ref(), Instant::now()).is_empty());
        assert!(arming.update(None, Instant::now()).is_empty());
    }

    #[test]
    fn it_rearms_only_after_six_hours_or_a_change() {
        let t0 = Instant::now();
        let mut arming = Arming::on(true);
        assert!(arming.update(None, t0).is_empty(), "nothing to take back");
        assert_eq!(arming.update(wanted("PC", 1, 0).as_ref(), t0).len(), 1);
        assert!(arming.update(wanted("PC", 1, 0).as_ref(), t0 + Duration::from_secs(60)).is_empty());
        assert_eq!(arming.update(wanted("PC", 1, 0).as_ref(), t0 + REARM_EVERY).len(), 1);
        assert_eq!(arming.update(wanted("PC", 2, 0).as_ref(), t0 + REARM_EVERY).len(), 1, "a device more");
        assert_eq!(arming.update(wanted("Other name", 2, 0).as_ref(), t0 + REARM_EVERY).len(), 1);
        assert_eq!(arming.update(None, t0 + REARM_EVERY), [json!({ "t": "disarm" })]);
        assert!(arming.update(None, t0 + REARM_EVERY).is_empty());
    }

    #[test]
    fn a_refused_set_is_sent_again_after_a_minute_and_can_still_be_taken_back() {
        let t0 = Instant::now();
        let mut arming = Arming::on(true);
        arming.refused(t0);
        assert!(!arming.armed());
        assert_eq!(arming.update(wanted("PC", 1, 0).as_ref(), t0).len(), 1);
        arming.refused(t0);
        assert!(arming.armed());
        assert!(arming.update(wanted("PC", 1, 0).as_ref(), t0 + Duration::from_secs(59)).is_empty());
        assert_eq!(arming.update(wanted("PC", 1, 0).as_ref(), t0 + RETRY_REFUSED).len(), 1);
        arming.refused(t0 + RETRY_REFUSED);
        assert_eq!(arming.update(None, t0 + RETRY_REFUSED), [json!({ "t": "disarm" })]);
    }

    #[test]
    fn many_devices_are_cut_to_sixteen_and_split_under_the_relays_text_limit() {
        assert!(wanted("PC", 0, 0).is_none());
        let messages = wanted("PC", 40, 1900).unwrap().messages(1_000);
        assert!(messages.len() > 1);
        assert!(messages.iter().all(|m| m.to_string().len() < 32 * 1024 && !m["items"].as_array().unwrap().is_empty()));
        assert_eq!(messages.iter().map(|m| m["items"].as_array().unwrap().len()).sum::<usize>(), MAX_DEVICES);
        assert_eq!(messages.iter().map(|m| m["first"] == true).collect::<Vec<_>>()[..2], [true, false]);
        let item = &messages[0]["items"][0];
        assert!(item["vapid"].as_str().unwrap().starts_with("vapid t="));
        assert!(["lost", "restart", "sleep"].iter().all(|w| item["bodies"][w].as_str().is_some_and(|b| !b.is_empty())));
    }

    #[test]
    fn the_topic_matches_the_relays() {
        assert_eq!(topic_of(Uuid::from_bytes([1; 16])), "6xksxYBXIJ6CJZdVhwJQ4kB6oTAvO-Wl");
    }

    #[test]
    fn time_away_is_told_in_whole_minutes() {
        assert_eq!([0, 200_000, 220_000, 3_600_000].map(minutes), [1, 3, 4, 60]);
    }
}
