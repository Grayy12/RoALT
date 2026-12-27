use std::path::PathBuf;

use super::state::hung;
use super::{Entry, Played, Tracker};
use crate::model::{CrashKind, InstanceState, LaunchTarget};

pub(super) const MAX_ENDED: usize = 30;

#[derive(Clone, Debug, PartialEq)]
pub struct Ended {
    pub instance_id: String,
    pub account_id: i64,
    pub kind: CrashKind,
    pub at: i64,
    pub uptime_ms: i64,
    pub reason: Option<String>,
    pub place_id: Option<i64>,
    pub log: Option<PathBuf>,
    pub pid: u32,
    pub started_at: i64,
    pub died_after_ms: Option<i64>,
    pub clues: String,
}

pub(super) const PLAY_GAP_MAX_MS: i64 = 5_000;

impl Played {
    pub(super) fn step(&mut self, place: Option<i64>, now: i64, flush: bool) -> Option<(i64, i64)> {
        let mut out = None;
        if self.place != place {
            out = self.place.filter(|_| self.ms > 0).map(|p| (p, self.ms));
            *self = Played { place, ..Played::default() };
        }
        if place.is_some() {
            if let Some(t) = self.tick {
                self.ms += (now - t).clamp(0, PLAY_GAP_MAX_MS);
            }
            self.tick = Some(now);
        }
        if flush && out.is_none() && self.ms > 0 {
            out = self.place.map(|p| (p, self.ms));
            self.ms = 0;
        }
        out
    }
}

impl Tracker {
    pub fn keep_server(&self, account_id: i64, visit: crate::model::ServerVisit) {
        self.unsaved_servers.lock().unwrap_or_else(|e| e.into_inner()).push((account_id, visit));
    }

    pub fn take_servers(&self, retry: bool) -> Vec<(i64, crate::model::ServerVisit)> {
        let mut out = Vec::new();
        if retry {
            out.append(&mut self.unsaved_servers.lock().unwrap_or_else(|e| e.into_inner()));
        }
        for e in self.entries().iter_mut().filter(|e| e.facts.in_game && !e.facts.teleporting) {
            if let (Some(job), Some(place)) = (&e.facts.job_id, e.facts.place_id)
                && e.server_seen.as_ref() != Some(job)
            {
                let private = e.server_seen.is_some()
                    || matches!(e.inst.target, LaunchTarget::PrivateLink { .. } | LaunchTarget::PrivateAccess { .. });
                out.push((
                    e.inst.account_id,
                    crate::model::ServerVisit {
                        place_id: place,
                        job_id: job.clone(),
                        private,
                        joined_at: crate::commands::now_ms(),
                    },
                ));
                e.server_seen = Some(job.clone());
                e.server_private = private;
            }
        }
        out
    }

    pub fn keep_playtime(&self, played: Vec<(i64, i64, i64)>) {
        self.unsaved_play.lock().unwrap_or_else(|e| e.into_inner()).extend(played);
    }

    pub fn take_playtime(&self, now: i64, flush: bool) -> Vec<(i64, i64, i64)> {
        let mut out = Vec::new();
        if flush {
            out.append(&mut self.unsaved_play.lock().unwrap_or_else(|e| e.into_inner()));
        }
        for e in self.entries().iter_mut() {
            let place = (e.inst.state == InstanceState::InGame).then_some(e.inst.place_id).flatten();
            if let Some((p, ms)) = e.played.step(place, now, flush) {
                out.push((e.inst.account_id, p, ms));
            }
        }
        out
    }

    pub fn take_crashes(&self) -> Vec<Ended> {
        std::mem::take(&mut *self.crashes.lock().unwrap_or_else(|e| e.into_inner()))
    }

    pub fn clear_ended(&self) {
        let mut entries = self.entries();
        let mut unsaved = self.unsaved_play.lock().unwrap_or_else(|e| e.into_inner());
        entries.retain(|e| {
            let keep = e.inst.state != InstanceState::Exited;
            if !keep && let Some(place) = e.played.place.filter(|_| e.played.ms > 0) {
                unsaved.push((e.inst.account_id, place, e.played.ms));
            }
            keep
        });
    }
}

pub(super) fn ended(e: &Entry, kind: CrashKind, now: i64) -> Ended {
    Ended {
        instance_id: e.inst.id.clone(),
        account_id: e.inst.account_id,
        kind,
        at: now,
        uptime_ms: (now - e.inst.started_at).max(0),
        reason: match kind {
            CrashKind::Hang => Some(hung()),
            CrashKind::Mem => Some(tr!("Commit size reached {mb} MB", mb = e.mem_mb)),
            CrashKind::Timed => Some(tr!(
                "Restarted on its timer after {hours} h",
                hours = (now - e.inst.started_at).max(0) / 3_600_000
            )),
            _ => e.facts.reason.clone(),
        },
        place_id: e.inst.place_id,
        log: e.log.clone(),
        pid: e.inst.pid,
        started_at: e.inst.started_at,
        died_after_ms: e.died_at.map(|d| (d - e.inst.started_at).max(0)),
        clues: format!(
            "pid {}, reached a game: {}, tiny and hide done: {}, hung polls {}, followed directly: {}, last job known: {}, disconnected: {}, left: {}, human check: {}, refused sign-in: {}, replaced: {}, teleporting: {}, closing: {}, relaunches: {}",
            e.inst.pid,
            e.in_game_at.is_some(),
            e.window_seen,
            e.hung_polls,
            e.adopted,
            e.facts.job_id.is_some(),
            e.facts.disconnected,
            e.facts.left,
            e.facts.challenged,
            e.facts.auth_failed,
            e.facts.replaced,
            e.facts.teleporting,
            e.closing,
            e.inst.rejoins,
        ),
    }
}

pub(super) fn prune(entries: &mut Vec<Entry>) {
    loop {
        let ended = entries.iter().enumerate().filter(|(_, e)| {
            e.inst.state == InstanceState::Exited && e.relaunching.is_none() && e.played.place.is_none()
        });
        if ended.clone().count() <= MAX_ENDED {
            return;
        }
        let Some((i, _)) = ended.min_by_key(|(_, e)| e.inst.ended_at) else { return };
        entries.remove(i);
    }
}
