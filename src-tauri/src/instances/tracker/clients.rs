use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::{Entry, Live, Procs, REBIND_MS, TELEPORT_MS, Tracker, client_of};
use crate::instances::afk;
use crate::instances::metrics::mem_throttled;
use crate::instances::remote_input;
use crate::model::{Instance, InstanceState, Limits};

pub(super) const LOAD_FREE_MS: i64 = 300_000;
pub(super) const HANG_FREE_POLLS: u32 = 5;
const CLIENT_CHECK_TTL: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StatusCounts {
    pub in_game_or_joining: usize,
    pub disconnected: usize,
    pub given_up: usize,
}

pub struct Seen {
    pub id: String,
    pub account_id: i64,
    pub pid: u32,
    pub t0: u64,
    pub held: bool,
    pub loads: bool,
    pub hung: bool,
    pub in_game_at: Option<i64>,
    pub log_at: i64,
    pub fps_in_force: Option<u16>,
    pub fps_source: crate::model::FpsSource,
    pub limits: Limits,
    pub gpu: Option<crate::model::Gpu>,
    pub gpu_adapter: Option<String>,
    pub micro: bool,
    pub place_id: Option<i64>,
    pub universe_id: Option<i64>,
}

const FALLEN_MS: i64 = 24 * 3_600_000;

impl Entry {
    pub(super) fn runs_free(&self, now: i64) -> bool {
        self.hung_polls >= HANG_FREE_POLLS || self.loads(now)
    }

    fn loads(&self, now: i64) -> bool {
        let may_take = if self.in_game_at.is_none() { LOAD_FREE_MS } else { TELEPORT_MS };
        self.loading_since.is_some_and(|t| now - t < may_take)
    }

    fn fell(&self, now: i64) -> bool {
        matches!(self.inst.state, InstanceState::Disconnected | InstanceState::Exited)
            && !self.closing
            && !self.inst.held
            && self.relaunching.is_none()
            && self.inst.ended_at.is_none_or(|t| now - t < FALLEN_MS)
            && (self.gave_up.is_some() || self.cause().is_some())
    }
}

impl Tracker {
    pub fn list(&self) -> Vec<Instance> {
        let mut v: Vec<Instance> = self.entries().iter().map(|e| e.inst.clone()).collect();
        v.sort_by_key(|i| match i.state {
            InstanceState::Exited => (1, -i.ended_at.unwrap_or(0)),
            _ => (0, i.started_at),
        });
        v
    }

    pub fn get(&self, id: &str) -> Option<Instance> {
        self.entries().iter().find(|e| e.inst.id == id).map(|e| e.inst.clone())
    }

    pub fn bootstrappers(&self) -> Vec<(u32, Option<u64>)> {
        self.entries()
            .iter()
            .filter(|e| !e.adopted && e.alive && e.inst.state != InstanceState::Exited)
            .map(|e| (e.inst.pid, e.start_time))
            .collect()
    }

    #[cfg(windows)]
    pub fn awaiting_client(&self) -> bool {
        self.entries().iter().any(|e| !e.adopted && e.inst.state != InstanceState::Exited)
    }

    pub fn fallen(&self, now: i64) -> Vec<Instance> {
        let entries = self.entries();
        let newest = |e: &Entry| {
            entries.iter().all(|o| {
                o.inst.account_id != e.inst.account_id
                    || o.inst.id == e.inst.id
                    || o.inst.started_at < e.inst.started_at
            })
        };
        entries.iter().filter(|e| e.fell(now) && newest(e)).map(|e| e.inst.clone()).collect()
    }

    pub fn has_live_client(&self, account_id: i64) -> bool {
        self.entries().iter().any(|e| {
            e.inst.account_id == account_id
                && (e.inst.state.arrived() || matches!(e.inst.state, InstanceState::Starting | InstanceState::Joining))
        })
    }

    pub fn live_logs(&self) -> Vec<PathBuf> {
        self.entries().iter().filter(|e| e.inst.state != InstanceState::Exited).filter_map(|e| e.log.clone()).collect()
    }

    pub fn follows(&self, pid: u32) -> bool {
        self.entries().iter().any(|e| e.inst.pid == pid && e.inst.state != InstanceState::Exited)
    }

    pub fn any_running(&self) -> bool {
        self.entries().iter().any(|e| e.inst.state != InstanceState::Exited)
    }

    pub fn any_live(&self) -> bool {
        self.entries().iter().any(|e| e.live())
    }

    pub fn set_limits(&self, id: &str, limits: Limits) -> Option<(Limits, Option<(u32, u64)>)> {
        let mut entries = self.entries();
        let e = entries.iter_mut().find(|e| e.inst.id == id && e.inst.state != InstanceState::Exited)?;
        let prev = std::mem::replace(&mut e.inst.limits, limits);
        Some((prev, client_of(e)))
    }

    pub fn set_held(&self, id: &str, on: bool) -> bool {
        let mut entries = self.entries();
        let Some(e) = entries.iter_mut().find(|e| e.inst.id == id && e.inst.state != InstanceState::Exited) else {
            return false;
        };
        e.inst.held = on;
        if on {
            e.stop_relaunch();
            (e.timed, e.mem_strikes) = (false, 0);
        }
        true
    }

    pub fn set_anti_afk(&self, id: &str, on: bool) -> bool {
        let mut entries = self.entries();
        let Some(e) = entries.iter_mut().find(|e| e.inst.id == id && e.inst.state != InstanceState::Exited) else {
            return false;
        };
        e.inst.anti_afk = on;
        true
    }

    pub fn set_account_anti_afk(&self, account_id: i64, on: bool) {
        for e in self
            .entries()
            .iter_mut()
            .filter(|e| e.inst.account_id == account_id && e.inst.state != InstanceState::Exited)
        {
            e.inst.anti_afk = on;
        }
    }

    pub fn afk_clients(&self) -> Vec<afk::AfkClient> {
        self.entries()
            .iter()
            .filter(|e| e.inst.state == InstanceState::InGame && e.inst.anti_afk && !e.inst.held && !e.closing)
            .filter_map(|e| {
                let (pid, _) = client_of(e)?;
                Some(afk::AfkClient { id: e.inst.id.clone(), pid, since: e.inst.afk_at.or(e.in_game_at)? })
            })
            .collect()
    }

    #[cfg(windows)]
    pub fn arrived_windows(&self) -> Vec<(i64, u32)> {
        self.entries()
            .iter()
            .filter(|e| e.inst.state.arrived() && e.window_seen)
            .filter_map(|e| Some((e.inst.account_id, client_of(e)?.0)))
            .collect()
    }

    pub fn mark_afk(&self, id: &str, at: i64) {
        if let Some(e) = self.entries().iter_mut().find(|e| e.inst.id == id) {
            e.inst.afk_at = Some(at);
        }
    }

    pub fn clients(&self) -> Vec<(String, u32, u64, Limits)> {
        self.entries()
            .iter()
            .filter(|e| e.inst.state != InstanceState::Exited)
            .filter_map(|e| client_of(e).map(|(pid, t0)| (e.inst.id.clone(), pid, t0, e.inst.limits)))
            .collect()
    }

    pub fn window_pid(&self, id: &str) -> Option<u32> {
        let (pid, t0) = self.window_candidate(id)?;
        let now = Instant::now();
        let fresh = |at: Instant| now.saturating_duration_since(at) < CLIENT_CHECK_TTL;
        let checks = || self.client_checks.lock().unwrap_or_else(|e| e.into_inner());
        if checks().iter().any(|&(p, t, at)| p == pid && t == t0 && fresh(at)) {
            return Some(pid);
        }
        if !same_client(&Live, pid, t0) {
            return None;
        }
        let mut kept = checks();
        kept.retain(|&(_, _, at)| fresh(at));
        kept.push((pid, t0, now));
        Some(pid)
    }

    pub fn window_client(&self, id: &str) -> Option<remote_input::Client> {
        let pid = self.window_pid(id)?;
        let started = self.window_candidate(id).filter(|(p, _)| *p == pid)?.1;
        Some(remote_input::Client { pid, started })
    }

    fn window_candidate(&self, id: &str) -> Option<(u32, Option<u64>)> {
        self.entries()
            .iter()
            .find(|e| e.inst.id == id && e.inst.state != InstanceState::Exited && e.adopted && e.alive)
            .map(|e| (e.inst.pid, e.start_time))
    }

    #[cfg(test)]
    pub(super) fn window_pid_of(&self, id: &str, procs: &dyn Procs) -> Option<u32> {
        let (pid, t0) = self.window_candidate(id)?;
        same_client(procs, pid, t0).then_some(pid)
    }

    pub fn status_counts(&self) -> StatusCounts {
        let mut counts = StatusCounts::default();
        for e in self.entries().iter().filter(|e| e.inst.state != InstanceState::Exited) {
            if e.gave_up.is_some() {
                counts.given_up += 1;
            } else if e.inst.state == InstanceState::Disconnected {
                counts.disconnected += 1;
            } else {
                counts.in_game_or_joining += 1;
            }
        }
        counts
    }

    pub fn free(&self, full_quality: &[i64], now: i64) -> Vec<String> {
        self.entries()
            .iter()
            .filter(|e| {
                e.inst.state != InstanceState::Exited
                    && (e.runs_free(now) || e.inst.held || full_quality.contains(&e.inst.account_id))
            })
            .map(|e| e.inst.id.clone())
            .collect()
    }

    pub fn seen(&self, now: i64) -> Vec<Seen> {
        self.entries()
            .iter()
            .filter(|e| e.inst.state != InstanceState::Exited)
            .filter_map(|e| {
                let (pid, t0) = client_of(e)?;
                Some(Seen {
                    id: e.inst.id.clone(),
                    account_id: e.inst.account_id,
                    pid,
                    t0,
                    held: e.inst.held,
                    loads: e.loads(now),
                    hung: e.hung_polls >= HANG_FREE_POLLS,
                    in_game_at: e.in_game_at,
                    log_at: e.log_grew_at,
                    fps_in_force: e.inst.fps_in_force,
                    fps_source: e.inst.fps_source,
                    limits: e.inst.limits,
                    gpu: e.inst.gpu,
                    gpu_adapter: e.inst.gpu_adapter.clone(),
                    micro: e.inst.micro,
                    place_id: e.inst.place_id,
                    universe_id: e.inst.universe_id,
                })
            })
            .collect()
    }

    pub fn loading(&self, now: i64) -> Vec<String> {
        self.entries()
            .iter()
            .filter(|e| e.inst.state != InstanceState::Exited && !e.inst.held && e.loads(now))
            .map(|e| e.inst.id.clone())
            .collect()
    }

    pub fn first_loading(&self, now: i64) -> bool {
        self.entries().iter().any(|e| {
            e.inst.state != InstanceState::Exited
                && !e.inst.held
                && e.in_game_at.is_none()
                && e.loading_since.is_some_and(|t| now - t < REBIND_MS)
        })
    }

    pub fn set_tuned(&self, tuned: &HashMap<String, crate::instances::tuner::Tuned>) -> bool {
        let mut changed = false;
        for e in self.entries().iter_mut() {
            let now = tuned.get(&e.inst.id).copied();
            changed |= now != e.inst.tuned;
            e.inst.tuned = now;
        }
        changed
    }

    pub fn set_in_force(&self, in_force: &[(String, Limits)]) -> bool {
        let mut changed = false;
        for e in self.entries().iter_mut() {
            let now = in_force.iter().find(|(id, _)| *id == e.inst.id).map_or_else(Limits::default, |(_, l)| *l);
            changed |= now != e.inst.applied_limits;
            e.inst.applied_limits = now;
        }
        changed
    }

    pub fn throttle(&self, limit_mb: u32, now: i64) -> (Vec<String>, bool) {
        let (mut held, mut changed) = (Vec::new(), false);
        for e in self.entries().iter_mut().filter(|e| e.inst.state != InstanceState::Exited) {
            let first_load = e.in_game_at.is_none() && e.loads(now);
            let t = !e.inst.held && !first_load && mem_throttled(e.inst.throttled, e.mem_mb, limit_mb);
            changed |= t != e.inst.throttled;
            e.inst.throttled = t;
            if t {
                held.push(e.inst.id.clone());
            }
        }
        (held, changed)
    }
}

fn same_client(procs: &dyn Procs, pid: u32, t0: Option<u64>) -> bool {
    match (procs.start_time(pid), t0) {
        (Some(seen), Some(t0)) => seen == t0,
        (Some(_), None) => false,
        (None, _) => procs.unreadable_client(pid),
    }
}
