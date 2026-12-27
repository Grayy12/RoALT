use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use super::history::{ended, prune};
use super::state::{Transition, forget_game, may_appear, settle};
use super::{Entry, Procs, Tracker};
use crate::instances::logwatch::{self, LogFacts};
use crate::instances::process::{ProcInfo, UNREAD_START};
use crate::model::{InstanceState, LaunchTarget};

pub const LOG_SKEW_SECS: u64 = 3;
const LOG_STARTUP_SECS: u64 = 15;
pub(super) const WRITER_AFTER_MS: i64 = 2_000;

impl Tracker {
    pub fn bind_log(&self, id: &str, log: PathBuf, offset: u64, facts: LogFacts) {
        if let Some(e) = self.entries().iter_mut().find(|e| e.inst.id == id) {
            (e.log, e.offset, e.facts) = (Some(log), offset, facts);
        }
    }

    pub(super) fn poll(
        &self,
        dir: Option<&Path>,
        procs: &dyn Procs,
        user_of: &dyn Fn(i64) -> Option<i64>,
        now: i64,
    ) -> Vec<Transition> {
        let mut work: Vec<Entry> =
            self.entries().iter().filter(|e| e.inst.state != InstanceState::Exited).cloned().collect();
        if work.is_empty() {
            return Vec::new();
        }
        let mut taken: Vec<u32> = work.iter().filter(|e| e.adopted).map(|e| e.inst.pid).collect();
        let mut taken_logs: Vec<PathBuf> = work.iter().filter_map(|e| e.log.clone()).collect();
        let all_btids: Vec<(String, i64)> =
            work.iter().filter(|e| e.btid != 0).map(|e| (e.inst.id.clone(), e.btid)).collect();
        let mut roblox = None;
        let mut logs = None;
        for e in &mut work {
            if !e.user_checked {
                e.expected_user = user_of(e.inst.account_id);
                e.user_checked = true;
            }
            let other_btids: Vec<i64> = all_btids.iter().filter(|(id, _)| *id != e.inst.id).map(|(_, b)| *b).collect();
            observe(e, dir, procs, &mut roblox, &mut logs, &mut taken, &mut taken_logs, &other_btids, now);
        }
        let mut entries = self.entries();
        let mut moved = Vec::new();
        for w in work {
            let Some(e) = entries.iter_mut().find(|e| e.inst.id == w.inst.id) else { continue };
            let closing = e.closing && (e.adopted || !w.adopted);
            let old = std::mem::replace(e, w);
            e.closing = closing;
            e.inst.rejoins = old.inst.rejoins;
            (e.inst.limits, e.inst.applied_limits) = (old.inst.limits, old.inst.applied_limits);
            e.inst.tuned = old.inst.tuned;
            (e.inst.anti_afk, e.inst.afk_at) = (old.inst.anti_afk, old.inst.afk_at);
            (e.inst.throttled, e.inst.micro, e.inst.micro_size, e.window_seen) =
                (old.inst.throttled, old.inst.micro, old.inst.micro_size, old.window_seen);
            (e.gave_up, e.relaunching, e.relaunch_at) = (old.gave_up, old.relaunching, old.relaunch_at);
            (e.inst.relaunching, e.inst.relaunch_problem) = (old.inst.relaunching, old.inst.relaunch_problem.clone());
            let had_game = old.in_game_at.is_some();
            (e.mem_strikes, e.mem_mb, e.mem_restart) = (old.mem_strikes, old.mem_mb, old.mem_restart);
            (e.timed, e.timed_restart, e.session_at) = (old.timed, old.timed_restart, old.session_at);
            e.played = old.played.clone();
            e.stuck_checked_at = old.stuck_checked_at;
            e.stuck_strikes = if e.log_grew_at == old.log_grew_at { old.stuck_strikes } else { 0 };
            if let Some(kind) = settle(e, now) {
                self.crashes.lock().unwrap_or_else(|e| e.into_inner()).push(ended(e, kind, now));
            }
            if e.inst != old.inst {
                moved.push(Transition {
                    before: old.inst,
                    after: e.inst.clone(),
                    first_game: !had_game && e.in_game_at.is_some(),
                    reason: e.facts.reason.clone(),
                });
            }
        }
        prune(&mut entries);
        moved
    }
}

#[allow(clippy::too_many_arguments)]
fn observe(
    e: &mut Entry,
    dir: Option<&Path>,
    procs: &dyn Procs,
    roblox: &mut Option<Vec<ProcInfo>>,
    logs: &mut Option<Vec<logwatch::PlayerLog>>,
    taken: &mut Vec<u32>,
    taken_logs: &mut Vec<PathBuf>,
    other_btids: &[i64],
    now: i64,
) {
    let seen = procs.start_time(e.inst.pid);
    if e.start_time == Some(UNREAD_START) {
        e.start_time = seen;
    }
    let first = *e.start_time.get_or_insert(seen.unwrap_or(UNREAD_START));
    let unreadable = seen.is_none() && procs.unreadable_client(e.inst.pid);
    e.alive = seen == Some(first) || unreadable;
    if unreadable && !e.unreadable_said {
        e.unreadable_said = true;
        log::warn!("instance {}: process {} can't be read but is still running: following it", e.inst.id, e.inst.pid);
    }
    if e.alive {
        e.died_at = None;
    } else {
        e.died_at.get_or_insert(now);
    }
    if !e.adopted && !e.alive {
        e.gone_at.get_or_insert(now);
    }
    if e.alive && e.adopted {
        e.hung_polls = if procs.hung(e.inst.pid) { e.hung_polls.saturating_add(1) } else { 0 };
    }
    let Some(dir) = dir else { return };
    let launched = UNIX_EPOCH.checked_add(Duration::from_millis(e.inst.started_at.max(0) as u64)).unwrap_or(UNIX_EPOCH);
    let after = first.max(u64::try_from(e.inst.started_at / 1000 - 1).unwrap_or(0));

    if !e.alive && e.adopted && may_appear(e, now) {
        let logs: &[logwatch::PlayerLog] = logs.get_or_insert_with(|| logwatch::player_logs(dir));
        let relaunch_log = logwatch::find_log_in(logs, e.btid, launched)
            .filter(|p| created_secs(p).is_some_and(|c| c > after + LOG_SKEW_SECS))
            .or_else(|| {
                e.expected_user
                    .and_then(|uid| logwatch::find_log_by_user(logs, uid, launched, taken_logs, other_btids))
                    .filter(|p| created_secs(p).is_some_and(|c| c > after + LOG_SKEW_SECS))
            });
        if let Some(path) = relaunch_log
            && let Some(created) = created_secs(&path)
            && let Some(p) = pick_client(roblox.get_or_insert_with(|| procs.roblox()), Some(created), after, taken)
        {
            log::info!("instance {}: rebound from process {} to {} (updater relaunch)", e.inst.id, e.inst.pid, p.pid);
            adopt(e, p, taken);
            if e.log.as_ref() != Some(&path) {
                taken_logs.push(path.clone());
                e.log = Some(path);
                e.offset = 0;
                e.facts = LogFacts::default();
            }
        }
    }
    if e.log.is_none() {
        let logs: &[logwatch::PlayerLog] = logs.get_or_insert_with(|| logwatch::player_logs(dir));
        e.log = logwatch::find_log_in(logs, e.btid, launched).or_else(|| {
            let uid = e.expected_user?;
            let path = logwatch::find_log_by_user(logs, uid, launched, taken_logs, other_btids)?;
            log::info!("instance {}: bound client log by user id {uid} (browser tracker id not in log)", e.inst.id);
            Some(path)
        });
        if let Some(path) = &e.log {
            taken_logs.push(path.clone());
        }
    }
    if e.alive
        && let Some(p) = procs.client_under(e.inst.pid).filter(|p| !taken.contains(&p.pid))
    {
        log::debug!("instance {}: adopted client process {} below process {}", e.inst.id, p.pid, e.inst.pid);
        adopt(e, p, taken);
    }
    if !e.adopted
        && let Some(path) = &e.log
        && let Some(p) = pick_client(roblox.get_or_insert_with(|| procs.roblox()), created_secs(path), after, taken)
    {
        log::debug!("instance {}: adopted client process {} behind bootstrapper {}", e.inst.id, p.pid, e.inst.pid);
        adopt(e, p, taken);
    }
    if let Some(path) = e.log.clone() {
        let path = &path;
        let (account, id) = (e.inst.account_id, &e.inst.id);
        let on_problem = |p: &str, n: usize| {
            let times = if n > 1 { format!(" (x{n})") } else { String::new() };
            log::info!(target: "roblox", "account {account} instance {id}: {p}{times}");
        };
        match logwatch::read_new(path, e.offset, &mut e.facts, on_problem) {
            Ok(offset) => {
                if offset > e.offset {
                    e.log_grew_at = now;
                }
                if offset > e.offset && e.died_at.is_some_and(|d| now - d >= WRITER_AFTER_MS) {
                    if e.writer_at.is_none() {
                        log::warn!(
                            "instance {}: process {} is gone but its log still grows: a client is running",
                            e.inst.id,
                            e.inst.pid
                        );
                    }
                    e.writer_at = Some(now);
                }
                let from = std::mem::replace(&mut e.offset, offset);
                if e.inst.target == LaunchTarget::Home
                    && logwatch::left_game(path, from.min(offset), offset).unwrap_or_default()
                {
                    forget_game(e);
                }
            }
            Err(err) if e.log_warned => log::debug!("instance {}: client log not readable: {err}", e.inst.id),
            Err(err) => {
                e.log_warned = true;
                log::warn!("instance {}: client log not readable: {err}", e.inst.id);
            }
        }
    }
    if e.writer_at.is_some()
        && let Some(p) = pick_client(
            roblox.get_or_insert_with(|| procs.roblox()),
            e.log.as_deref().and_then(created_secs),
            after,
            taken,
        )
    {
        log::info!("instance {}: rebound from process {} to {} (it writes its log)", e.inst.id, e.inst.pid, p.pid);
        adopt(e, p, taken);
    }
}

pub(super) fn adopt(e: &mut Entry, p: ProcInfo, taken: &mut Vec<u32>) {
    e.inst.pid = p.pid;
    e.start_time = Some(p.start_time);
    e.adopted = true;
    e.alive = true;
    e.died_at = None;
    e.writer_at = None;
    e.loading_since = None;
    taken.push(p.pid);
}

pub(super) fn pick_client(procs: &[ProcInfo], log_created: Option<u64>, after: u64, taken: &[u32]) -> Option<ProcInfo> {
    let c = log_created?;
    procs
        .iter()
        .filter(|p| {
            p.start_time >= after
                && !taken.contains(&p.pid)
                && p.start_time <= c.saturating_add(LOG_SKEW_SECS)
                && c <= p.start_time.saturating_add(LOG_STARTUP_SECS)
        })
        .min_by_key(|p| p.start_time.abs_diff(c))
        .cloned()
}

pub(super) fn created_secs(path: &Path) -> Option<u64> {
    let created = std::fs::metadata(path)
        .and_then(|m| m.created())
        .inspect_err(|e| log::debug!("log creation time unreadable: {e}"))
        .ok()?;
    Some(created.duration_since(UNIX_EPOCH).ok()?.as_secs())
}
