use std::sync::Arc;
use std::time::{Duration, Instant};

use super::config::RateLimit;
use super::{Group, Inflow};

const MAX_THROTTLE_STEP: Duration = Duration::from_secs(1);

pub(super) struct Bucket {
    limit: RateLimit,
    bytes: f64,
    msgs: f64,
    pub(super) last: Instant,
}

impl Bucket {
    pub(super) fn new(limit: RateLimit) -> Self {
        Self { limit, bytes: limit.burst_bytes, msgs: limit.burst_msgs, last: Instant::now() }
    }

    pub(super) fn take(&mut self, bytes: usize) -> bool {
        self.take_at(bytes, Instant::now())
    }

    fn refill(&mut self, now: Instant) {
        let dt = now.saturating_duration_since(self.last).as_secs_f64();
        self.last = now;
        self.bytes = (self.bytes + dt * self.limit.bytes_per_sec).min(self.limit.burst_bytes);
        self.msgs = (self.msgs + dt * self.limit.msgs_per_sec).min(self.limit.burst_msgs);
    }

    pub(super) fn take_at(&mut self, bytes: usize, now: Instant) -> bool {
        self.refill(now);
        let bytes = (bytes as f64).min(self.limit.burst_bytes);
        if self.bytes < bytes || self.msgs < 1.0 {
            return false;
        }
        self.bytes -= bytes;
        self.msgs -= 1.0;
        true
    }

    pub(super) fn wait_at(&mut self, bytes: usize, now: Instant) -> Duration {
        self.refill(now);
        let bytes = (bytes as f64).min(self.limit.burst_bytes);
        let for_bytes = (bytes - self.bytes).max(0.0) / self.limit.bytes_per_sec;
        let for_msgs = (1.0 - self.msgs).max(0.0) / self.limit.msgs_per_sec;
        Duration::from_secs_f64(for_bytes.max(for_msgs).min(MAX_THROTTLE_STEP.as_secs_f64()))
    }

    fn charge_at(&mut self, bytes: usize, now: Instant) {
        self.refill(now);
        self.bytes = (self.bytes - bytes as f64).max(-self.limit.burst_bytes);
        self.msgs = (self.msgs - 1.0).max(-self.limit.burst_msgs);
    }
}

pub(super) struct Decay {
    value: f64,
    at: Instant,
}

impl Default for Decay {
    fn default() -> Self {
        Self { value: 0.0, at: Instant::now() }
    }
}

impl Decay {
    fn at(&mut self, now: Instant) -> f64 {
        let dt = now.saturating_duration_since(self.at).as_secs_f64();
        self.at = now;
        self.value *= (-dt).exp();
        self.value
    }

    pub(super) fn add(&mut self, amount: f64, now: Instant) {
        self.at(now);
        self.value += amount;
    }
}

fn fair_share(rate: f64, siblings: usize, limit: f64) -> bool {
    rate * siblings.max(1) as f64 <= limit
}

impl Inflow {
    pub(super) fn new(limit: RateLimit) -> Self {
        Self { bucket: Bucket::new(limit), recent: Decay::default(), children: 0 }
    }

    fn recent_at(&mut self, now: Instant) -> f64 {
        self.recent.at(now)
    }

    fn charge_at(&mut self, bytes: usize, now: Instant) {
        self.recent.add(bytes as f64, now);
        self.bucket.charge_at(bytes, now);
    }

    fn fair_for(&self, child: f64) -> bool {
        fair_share(child, self.children, self.bucket.limit.bytes_per_sec)
    }
}

pub(super) fn connects_spent(known: &[Option<Arc<Group>>], now: Instant) -> bool {
    let mut child: Option<Option<f64>> = None;
    for group in known {
        let Some(group) = group else {
            child = Some(None);
            continue;
        };
        let siblings = group.rate().children;
        let mut slot = group.slot();
        let limit = slot.connects.limit.msgs_per_sec;
        let fair = match child {
            None => false,
            Some(Some(tried)) => fair_share(tried, siblings, limit),
            Some(None) => fair_share(slot.newcomers.at(now), siblings + 1, limit),
        };
        if !fair && !slot.connects.wait_at(0, now).is_zero() {
            return true;
        }
        child = Some(Some(slot.tried.at(now)));
    }
    false
}

pub(super) fn inflow_wait(groups: &[Arc<Group>], len: usize, now: Instant) -> Duration {
    let mut child = None;
    for group in groups {
        let mut rate = group.rate();
        if !child.is_some_and(|recent| rate.fair_for(recent)) {
            let wait = rate.bucket.wait_at(len, now);
            if !wait.is_zero() {
                return wait;
            }
        }
        child = Some(rate.recent_at(now));
    }
    Duration::ZERO
}

pub(super) fn inflow_charge(groups: &[Arc<Group>], len: usize, now: Instant) {
    for group in groups {
        group.rate().charge_at(len, now);
    }
}
