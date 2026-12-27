use std::time::{Duration, Instant};

use reqwest::StatusCode;
use reqwest::header::RETRY_AFTER;
use serde_json::{Value, json};

use super::Outbox;
use super::events::Event;
use super::webhook_config::{Webhook, webhook};
use crate::App;
use crate::error::{AppError, Result};
use crate::model::PingLevel;

pub(super) const GAP: Duration = Duration::from_secs(2);
pub(super) const MAX_QUEUED: usize = 50;
pub(super) const MAX_RETRIES: u32 = 6;
const MAX_LINES: usize = 15;
pub(super) const MAX_DESCRIPTION: usize = 4096;

fn add_ping(body: &mut Value, ping: &str) {
    let (key, rest) = match ping.strip_prefix("<@&") {
        Some(r) => ("roles", r),
        None => ("users", ping.strip_prefix("<@").unwrap_or_default()),
    };
    let Some(id) = rest.strip_suffix('>') else { return };
    body["content"] = json!(ping);
    body["allowed_mentions"][key] = json!([id]);
}

pub fn message(events: &[Event], ping: &str, ping_level: PingLevel) -> Value {
    let mut reports_first: Vec<&Event> = events.iter().collect();
    reports_first.sort_by_key(|e| !matches!(e, Event::Report { .. }));
    let mut lines: Vec<String> = reports_first.into_iter().take(MAX_LINES).map(Event::line).collect();
    if events.len() > MAX_LINES {
        lines.push(trn!(events.len() - MAX_LINES, "…and {n} more.", "…and {n} more."));
    }
    let description: String = lines.join("\n").chars().take(MAX_DESCRIPTION).collect();
    let severity = events.iter().map(Event::severity).max();
    let color = match severity {
        Some(2) => 0xE5_48_4D,
        Some(1) => 0xFF_A0_5C,
        _ => 0xB4_F0_00,
    };
    let mut body = json!({
        "username": "RoALT",
        "allowed_mentions": { "parse": [] },
        "embeds": [{ "title": "RoALT", "description": description, "color": color }],
    });
    let min_sev = match ping_level {
        PingLevel::Urgent => 2,
        PingLevel::Warnings => 1,
    };
    if severity.is_some_and(|s| s >= min_sev) {
        add_ping(&mut body, ping);
    }
    body
}

pub(super) fn retry_after(body: &str, header: Option<&str>) -> Duration {
    let secs = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v.get("retry_after")?.as_f64())
        .or_else(|| header?.trim().parse::<f64>().ok())
        .filter(|s| s.is_finite() && *s >= 0.0)
        .unwrap_or(5.0);
    Duration::from_secs_f64(secs.min(600.0)).max(GAP)
}

impl Outbox {
    pub(super) fn push(&mut self, e: Event) {
        if self.queue.len() == MAX_QUEUED {
            log::warn!("discord: outbox full ({MAX_QUEUED}), oldest event dropped");
            self.queue.pop_front();
        }
        self.queue.push_back(e);
    }

    pub(super) fn due_in(&self, now: Instant) -> Option<Duration> {
        (!self.queue.is_empty()).then(|| self.not_before.map_or(Duration::ZERO, |t| t.saturating_duration_since(now)))
    }

    pub(super) fn take(&mut self, now: Instant) -> Vec<Event> {
        if self.not_before.is_some_and(|t| now < t) {
            return Vec::new();
        }
        self.queue.drain(..).collect()
    }

    pub(super) fn sent(&mut self, now: Instant) {
        self.retries = 0;
        self.not_before = Some(self.not_before.map_or(now + GAP, |t| t.max(now + GAP)));
    }

    pub(super) fn retry(&mut self, events: Vec<Event>, now: Instant, after: Duration) {
        for e in events.into_iter().rev() {
            self.queue.push_front(e);
        }
        while self.queue.len() > MAX_QUEUED {
            self.queue.pop_front();
        }
        self.not_before = Some(now + after.max(GAP));
    }

    pub(super) fn network_retry(&mut self, events: Vec<Event>, now: Instant) -> Option<Duration> {
        self.retries += 1;
        if self.retries > MAX_RETRIES {
            self.sent(now);
            return None;
        }
        let secs = 30u64.saturating_mul(1u64 << (self.retries - 1).min(4)).min(300);
        let wait = Duration::from_secs(secs);
        self.retry(events, now, wait);
        Some(wait)
    }
}

fn ping_settings(s: &App) -> (String, PingLevel) {
    s.db.settings().map(|v| (v.discord.ping, v.discord.ping_level)).unwrap_or_default()
}

pub async fn test(s: &App) -> Result<()> {
    let hook = webhook(s)?.ok_or_else(|| AppError::Invalid(tr!("Set a webhook first.")))?;
    let mut body = json!({
        "username": "RoALT",
        "allowed_mentions": { "parse": [] },
        "embeds": [{ "title": "RoALT", "description": format!("✅ {}", tr!("Test message: RoALT's alerts reach this channel.")), "color": 0xB4_F0_00 }],
    });
    add_ping(&mut body, &ping_settings(s).0);
    let now = Instant::now();
    let r = post(s, &hook, &body).await;
    match r {
        Ok(Some(wait)) => s.discord.outbox().retry(Vec::new(), now, wait),
        _ => s.discord.outbox().sent(now),
    }
    match r? {
        None => Ok(()),
        Some(wait) => Err(AppError::Invalid(tr!(
            "Discord is limiting messages. Try again in {seconds} s.",
            seconds = wait.as_secs().max(1)
        ))),
    }
}

async fn post(s: &App, hook: &Webhook, body: &Value) -> Result<Option<Duration>> {
    let http = s.discord.http.as_ref().map_err(|e| AppError::Internal(e.clone()))?;
    crate::http::note(hook.url.expose(), crate::model::Feature::Discord);
    let r = http.post(hook.url.expose()).json(body).send().await.map_err(|e| {
        let post_connect_timeout = e.is_timeout() && !e.is_connect();
        let msg = e.without_url().to_string();
        if post_connect_timeout {
            AppError::Internal(format!("Discord timed out: {msg}"))
        } else {
            AppError::Network(msg)
        }
    })?;
    match r.status() {
        st if st.is_success() => Ok(None),
        StatusCode::TOO_MANY_REQUESTS => {
            let header = r.headers().get(RETRY_AFTER).and_then(|v| v.to_str().ok()).map(str::to_owned);
            Ok(Some(retry_after(&r.text().await.unwrap_or_default(), header.as_deref())))
        }
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::NOT_FOUND => {
            Err(AppError::Invalid(tr!("Discord refused the webhook; it may have been deleted. Paste a new one.")))
        }
        st if st.is_client_error() => {
            Err(AppError::Invalid(tr!("Discord rejected the alert ({status}).", status = st.as_u16())))
        }
        st => Err(AppError::Network(tr!("Discord answered {status}.", status = st.as_u16()))),
    }
}

pub(super) async fn deliver(s: &App, events: Vec<Event>) {
    let hook = match webhook(s) {
        Ok(Some(h)) => h,
        Ok(None) => return,
        Err(e) => {
            log::info!("discord: {} event(s) dropped: {e}", events.len());
            return;
        }
    };
    let (ping_to, ping_level) = ping_settings(s);
    let now = Instant::now();
    match post(s, &hook, &message(&events, &ping_to, ping_level)).await {
        Ok(None) => s.discord.outbox().sent(now),
        Ok(Some(wait)) => {
            log::info!("discord: rate limited, waiting {} s", wait.as_secs());
            s.discord.outbox().retry(events, now, wait);
        }
        Err(AppError::Network(e)) => {
            let n = events.len();
            match s.discord.outbox().network_retry(events, now) {
                Some(wait) => log::warn!("discord: message not sent, trying again in {} s: {e}", wait.as_secs()),
                None => log::warn!("discord: {n} event(s) dropped after {MAX_RETRIES} network failures: {e}"),
            }
        }
        Err(e) => {
            log::warn!("discord: message not sent: {e}");
            s.discord.outbox().sent(now);
        }
    }
}
