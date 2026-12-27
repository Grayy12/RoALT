use super::{Entry, Tracker};
use crate::instances::metrics::mem_strikes;
use crate::model::{CrashKind, Instance, InstanceState, NextAction, NextKind};

const MIN_TIMED_GAP_MS: i64 = 180_000;

impl Tracker {
    pub fn mark_closing(&self, id: &str) -> Option<(u32, Option<u64>)> {
        self.mark_restart(id, None)
    }

    pub fn mark_restart(&self, id: &str, cause: Option<CrashKind>) -> Option<(u32, Option<u64>)> {
        let mut entries = self.entries();
        let e = entries.iter_mut().find(|e| e.inst.id == id && e.inst.state != InstanceState::Exited)?;
        e.closing = true;
        e.mem_restart = cause == Some(CrashKind::Mem);
        e.timed_restart = cause == Some(CrashKind::Timed);
        e.alive.then_some((e.inst.pid, e.start_time))
    }

    pub fn mark_all_closing(&self) {
        self.entries().iter_mut().for_each(|e| e.closing = true);
    }

    pub fn clear_closing(&self, id: &str) {
        if let Some(e) = self.entries().iter_mut().find(|e| e.inst.id == id) {
            e.closing = false;
            e.mem_restart = false;
            e.timed_restart = false;
        }
    }

    pub fn set_next(&self, v: &crate::model::Settings, full_quality: &[i64]) -> bool {
        let mut changed = false;
        for e in self.entries().iter_mut() {
            let next = next_actions(e, v, full_quality.contains(&e.inst.account_id));
            changed |= next != e.inst.next;
            e.inst.next = next;
        }
        changed
    }

    pub fn check_memory(
        &self,
        limit_mb: &dyn Fn(&Instance) -> u32,
        count: bool,
        private_mb: &dyn Fn(u32, u64) -> Option<u64>,
    ) {
        let read: Vec<(String, u32, u64)> =
            self.clients().into_iter().filter_map(|(id, pid, t0, _)| Some((id, pid, private_mb(pid, t0)?))).collect();
        for e in self.entries().iter_mut().filter(|e| !e.closing) {
            match read.iter().find(|(id, pid, _)| *id == e.inst.id && *pid == e.inst.pid) {
                Some(&(_, _, mb)) => {
                    if count {
                        e.mem_strikes = mem_strikes(e.mem_strikes, mb, limit_mb(&e.inst));
                    }
                    e.mem_mb = mb;
                }
                None if count && e.inst.state != InstanceState::Exited => e.mem_strikes = 0,
                None => {}
            }
        }
    }

    pub fn check_uptime(&self, restart_h: u32, now: i64, skip: &[String], hold: bool) {
        let mut entries = self.entries();
        let eligible = |e: &Entry| {
            restart_h > 0
                && !e.closing
                && e.inst.state == InstanceState::InGame
                && !e.inst.held
                && e.inst.note.is_none()
                && !skip.contains(&e.inst.id)
        };
        for e in entries.iter_mut() {
            e.restart_at = None;
            if !e.closing && !eligible(e) && !(hold && restart_h > 0) {
                e.timed = false;
            }
        }
        let busy = entries.iter().any(|e| {
            matches!(e.inst.state, InstanceState::Starting | InstanceState::Joining)
                || (e.inst.state != InstanceState::Exited
                    && ((e.timed && (!e.rejoin_seen || e.relaunching.is_some())) || e.timed_restart))
        });
        let in_game = entries.iter().filter(|e| eligible(e)).count() as i64;
        let mut due: Vec<&mut Entry> = entries.iter_mut().filter(|e| eligible(e) && !e.timed).collect();
        if due.is_empty() {
            return;
        }
        due.sort_by_key(|e| e.inst.started_at);
        let after = i64::from(restart_h) * 3_600_000;
        let gap = (after / in_game).max(MIN_TIMED_GAP_MS);
        let starts: Vec<i64> = due.iter().map(|e| e.inst.started_at).collect();
        let mut last = self.last_timed.lock().unwrap_or_else(|e| e.into_inner());
        for (e, t) in due.iter_mut().zip(schedule(&starts, after, gap, *last)) {
            e.restart_at = Some(t);
        }
        if !hold && !busy && due[0].restart_at.is_some_and(|t| t <= now) {
            due[0].timed = true;
            *last = Some(now);
        }
    }

    pub fn close_due(&self, close_h: u32, now: i64, skip: &[String]) -> Vec<String> {
        let after = i64::from(close_h) * 3_600_000;
        self.entries()
            .iter()
            .filter(|e| {
                close_h > 0
                    && !e.closing
                    && e.inst.state != InstanceState::Exited
                    && now - e.session_at >= after
                    && !skip.contains(&e.inst.id)
            })
            .map(|e| e.inst.id.clone())
            .collect()
    }

    pub fn newest_closable(&self, skip: &[String], keep_accounts: &[i64]) -> Option<String> {
        self.entries()
            .iter()
            .filter(|e| {
                !e.closing
                    && e.inst.state != InstanceState::Exited
                    && !skip.contains(&e.inst.id)
                    && !keep_accounts.contains(&e.inst.account_id)
            })
            .max_by_key(|e| e.inst.started_at)
            .map(|e| e.inst.id.clone())
    }

    pub fn carry_session(&self, to: &str, from: &str) {
        let mut entries = self.entries();
        let Some(at) = entries.iter().find(|e| e.inst.id == from).map(|e| e.session_at) else { return };
        if let Some(e) = entries.iter_mut().find(|e| e.inst.id == to) {
            e.session_at = at;
        }
    }
}

pub(super) fn next_actions(e: &Entry, v: &crate::model::Settings, full_quality: bool) -> Vec<NextAction> {
    if e.inst.held || e.closing {
        return Vec::new();
    }
    let in_game = e.inst.state == InstanceState::InGame;
    let afk = (v.anti_afk.enabled && e.inst.anti_afk && in_game)
        .then(|| e.inst.afk_at.or(e.in_game_at))
        .flatten()
        .map(|since| crate::instances::afk::due_at(since, v.anti_afk.interval_min));
    let restart = e.restart_at.filter(|_| in_game);
    let close = (v.close_after_h > 0 && e.inst.state != InstanceState::Exited && !full_quality)
        .then(|| e.session_at + i64::from(v.close_after_h) * 3_600_000);
    let mut next: Vec<NextAction> = [
        (NextKind::Relaunch, e.relaunch_at),
        (NextKind::AntiAfk, afk),
        (NextKind::Restart, restart),
        (NextKind::Close, close),
    ]
    .into_iter()
    .filter_map(|(kind, at)| Some(NextAction { kind, at: at? }))
    .collect();
    next.sort_by_key(|n| n.at);
    next
}

pub(super) fn schedule(starts: &[i64], after: i64, gap: i64, last: Option<i64>) -> Vec<i64> {
    let mut prev = last;
    starts
        .iter()
        .map(|&start| {
            let t = prev.map_or(start + after, |p| (start + after).max(p + gap));
            prev = Some(t);
            t
        })
        .collect()
}
