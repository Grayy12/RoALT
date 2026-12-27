use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use super::layout::saved_spots;
use super::{Entry, Tracker, client_of};
use crate::instances::limits;
use crate::instances::logwatch::LogFacts;
use crate::instances::process::{self, ProcInfo};
use crate::model::{Instance, InstanceState};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Saved {
    inst: Instance,
    btid: i64,
    start_time: u64,
    log: Option<PathBuf>,
    offset: u64,
    facts: LogFacts,
    in_game_at: Option<i64>,
    #[serde(default = "seen_before_it_was_saved")]
    window_seen: bool,
}

fn seen_before_it_was_saved() -> bool {
    true
}

impl Tracker {
    pub fn saved(&self) -> Vec<Saved> {
        self.entries()
            .iter()
            .filter(|e| e.inst.state != InstanceState::Exited)
            .filter_map(|e| {
                let (_, start_time) = client_of(e)?;
                let (log, facts) = (e.log.clone(), e.facts.clone());
                Some(Saved {
                    inst: e.inst.clone(),
                    btid: e.btid,
                    start_time,
                    log,
                    offset: e.offset,
                    facts,
                    in_game_at: e.in_game_at,
                    window_seen: e.window_seen,
                })
            })
            .collect()
    }

    pub fn persist(&self, db: &crate::storage::Db, due: bool) {
        self.persist_spots(db);
        let now = self.saved();
        let mut last = self.persisted.lock().unwrap_or_else(|e| e.into_inner());
        let moved = now.len() != last.len() || now.iter().zip(last.iter()).any(|(a, b)| a.inst != b.inst);
        if *last == now || !(moved || due) {
            return;
        }
        let rows: Vec<(String, String)> = now
            .iter()
            .filter_map(|c| match serde_json::to_string(c) {
                Ok(j) => Some((c.inst.id.clone(), j)),
                Err(e) => {
                    log::warn!("tracked instance {} not saved: {:?} error", c.inst.id, e.classify());
                    None
                }
            })
            .collect();
        match db.save_tracked(&rows) {
            Ok(()) => *last = now,
            Err(e) => log::warn!("could not save the tracked clients: {e}"),
        }
    }

    pub fn readopt(&self, saved: Vec<Saved>, roblox: &[ProcInfo], played: &[i64]) -> Vec<(u32, u64)> {
        let mut entries = self.entries();
        let mut out = Vec::new();
        for s in saved {
            if !readoptable(&s, roblox, &entries) {
                continue;
            }
            out.push((s.inst.pid, s.start_time));
            let mut e = Entry::new(s.inst, s.btid, Some(s.start_time), true);
            (e.log, e.offset, e.facts, e.in_game_at) = (s.log, s.offset, s.facts, s.in_game_at);
            e.window_seen = s.window_seen;
            entries.push(e);
        }
        let mut back: Vec<(i64, i64)> = entries
            .iter()
            .filter(|e| e.inst.state != InstanceState::Exited && !played.contains(&e.inst.account_id))
            .map(|e| (e.inst.started_at, e.inst.account_id))
            .collect();
        drop(entries);
        back.sort_unstable();
        self.reserve_slots(&back.into_iter().map(|b| b.1).collect::<Vec<_>>(), false);
        out
    }
}

pub(super) fn restore(app: &AppHandle) {
    let s = app.state::<crate::App>();
    if s.db.settings().is_ok_and(|v| v.keep_spots) {
        s.tracker.keep_spots(true, Some(saved_spots(&s.db)));
    }
    let saved: Vec<Saved> = match s.db.tracked() {
        Ok(rows) => rows
            .iter()
            .filter_map(|j| {
                serde_json::from_str(j)
                    .inspect_err(|e| {
                        log::warn!(
                            "a saved tracked client was dropped: {:?} error at {}:{}",
                            e.classify(),
                            e.line(),
                            e.column()
                        )
                    })
                    .ok()
            })
            .collect(),
        Err(e) => return log::warn!("could not read the tracked clients: {e}"),
    };
    if saved.is_empty() {
        return;
    }
    *s.tracker.persisted.lock().unwrap_or_else(|e| e.into_inner()) = saved.clone();
    let total = saved.len();
    #[cfg(target_os = "linux")]
    crate::launcher::follow::resume();
    let roblox = with_unreadable(&saved, process::roblox_processes(), process::unreadable_client);
    let found = s.tracker.readopt(saved, &roblox, &limits::played(&s));
    let mut old = 0;
    for &(pid, t0) in &found {
        if limits::reset_followed(pid, t0) {
            s.limiter.mark_old_job(pid);
            old += 1;
        }
    }
    if old > 0 {
        s.tuner.old_caps(old, crate::commands::now_ms());
    }
    s.multi.adopt(&found);
    log::info!("following {} client(s) from before RoALT restarted", found.len());
    if total > found.len() {
        log::debug!("{} saved client(s) no longer running, dropped", total - found.len());
    }
    s.tracker.persist(&s.db, true);
}

pub(super) fn with_unreadable(
    saved: &[Saved],
    mut roblox: Vec<ProcInfo>,
    is_unreadable: impl Fn(u32) -> bool,
) -> Vec<ProcInfo> {
    for s in saved {
        if !roblox.iter().any(|p| p.pid == s.inst.pid) && is_unreadable(s.inst.pid) {
            log::warn!(
                "instance {}: process {} can't be read but is still running: following it again",
                s.inst.id,
                s.inst.pid
            );
            roblox.push(ProcInfo { pid: s.inst.pid, start_time: s.start_time });
        }
    }
    roblox
}

pub(super) fn readoptable(s: &Saved, roblox: &[ProcInfo], entries: &[Entry]) -> bool {
    roblox.iter().any(|p| p.pid == s.inst.pid && p.start_time == s.start_time)
        && !entries
            .iter()
            .any(|e| e.inst.id == s.inst.id || (e.inst.pid == s.inst.pid && e.inst.state != InstanceState::Exited))
}
