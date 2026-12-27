use super::{Entry, STUCK_STRIKES, Sibling, Tracker};
use crate::instances::logwatch::LogFacts;
use crate::instances::reasons;
use crate::instances::reasons::Policy;
use crate::model::{CrashKind, Instance, InstanceState, LaunchTarget, PresenceKind};

const STUCK_IN_GAME_MS: i64 = 300_000;
const STUCK_QUIET_MS: i64 = 180_000;
const STUCK_GAP_MS: i64 = 120_000;

impl Entry {
    fn stuck_quiet(&self, now: i64) -> bool {
        self.inst.state == InstanceState::InGame
            && !self.facts.teleporting
            && !self.inst.held
            && !self.closing
            && self.in_game_at.is_some_and(|t| now - t >= STUCK_IN_GAME_MS)
            && now - self.log_grew_at >= STUCK_QUIET_MS
    }
}

impl Tracker {
    pub fn give_up(&self, id: &str, note: String) {
        if let Some(e) = self.entries().iter_mut().find(|e| e.inst.id == id) {
            if !e.closing {
                e.inst.note = Some(note.clone());
                e.by_itself = false;
            }
            e.gave_up = Some(note);
        }
    }

    pub fn set_rejoins(&self, id: &str, rejoins: u32, target: &LaunchTarget) {
        if let Some(e) = self.entries().iter_mut().find(|e| e.inst.id == id) {
            e.inst.rejoins = rejoins;
            e.inst.target = target.clone();
        }
    }

    pub fn relaunch_wanted(&self, id: &str, closed: bool) -> bool {
        let entries = self.entries();
        let Some(me) = entries.iter().find(|e| e.inst.id == id) else { return false };
        let Some(began) = me.relaunching else { return false };
        (closed || (!me.closing && me.cause().is_some()))
            && !entries
                .iter()
                .any(|e| e.inst.id != id && e.inst.account_id == me.inst.account_id && e.inst.started_at > began)
    }

    pub fn begin_relaunch(&self, id: &str, now: i64) -> bool {
        self.entries().iter_mut().find(|e| e.inst.id == id).is_some_and(|e| {
            e.inst.relaunching = true;
            e.relaunching.replace(e.relaunching.unwrap_or(now)).is_none()
        })
    }

    pub fn set_relaunch_problem(&self, id: &str, why: Option<String>) {
        if let Some(e) = self.entries().iter_mut().find(|e| e.inst.id == id && e.relaunching.is_some()) {
            e.inst.relaunch_problem = why;
        }
    }

    pub fn set_relaunch_at(&self, id: &str, at: Option<i64>) {
        if let Some(e) = self.entries().iter_mut().find(|e| e.inst.id == id && e.relaunching.is_some()) {
            e.relaunch_at = at;
        }
    }

    pub fn is_relaunching(&self, id: &str) -> bool {
        self.entries().iter().any(|e| e.inst.id == id && e.relaunching.is_some())
    }

    pub fn end_relaunch(&self, id: &str) {
        if let Some(e) = self.entries().iter_mut().find(|e| e.inst.id == id) {
            e.stop_relaunch();
        }
    }

    pub fn cause_of(&self, id: &str) -> Option<CrashKind> {
        self.entries().iter().find(|e| e.inst.id == id).and_then(Entry::cause)
    }

    pub fn cancel_relaunches(&self) {
        for e in self.entries().iter_mut() {
            e.stop_relaunch();
            e.closing |= e.inst.state == InstanceState::Exited;
        }
    }

    pub fn any_returning(&self) -> bool {
        self.entries().iter().any(|e| {
            e.relaunching.is_some() || matches!(e.inst.state, InstanceState::Starting | InstanceState::Joining)
        })
    }

    pub fn relaunches_open(&self) -> usize {
        self.entries()
            .iter()
            .filter(|e| {
                e.relaunching.is_some() && !e.closing && e.inst.state != InstanceState::Exited && e.cause().is_some()
            })
            .count()
    }

    pub fn stuck_candidates(&self, now: i64) -> Vec<(String, i64)> {
        self.entries()
            .iter()
            .filter(|e| e.stuck_quiet(now) && now - e.stuck_checked_at >= STUCK_GAP_MS)
            .map(|e| (e.inst.id.clone(), e.inst.account_id))
            .collect()
    }

    pub fn stuck_seen(&self, id: &str, kind: PresenceKind, now: i64) {
        let mut entries = self.entries();
        let Some(e) = entries.iter_mut().find(|e| e.inst.id == id && e.stuck_quiet(now)) else { return };
        e.stuck_checked_at = now;
        match kind {
            PresenceKind::InGame => e.stuck_strikes = 0,
            PresenceKind::Online | PresenceKind::Offline => {
                e.stuck_strikes += 1;
                log::info!(
                    "instance {id}: stuck candidate, its log is quiet and Roblox says {kind:?} (strike {})",
                    e.stuck_strikes
                );
                if e.stuck_strikes == STUCK_STRIKES {
                    log::warn!("instance {id}: {}", reasons::STUCK);
                }
            }
            PresenceKind::Studio | PresenceKind::Unknown => {}
        }
    }

    pub fn take_rejoins(&self) -> Vec<Rejoin> {
        let mut out = Vec::new();
        let mut entries = self.entries();
        let live: Vec<Sibling> = entries
            .iter()
            .filter(|e| e.inst.state == InstanceState::InGame)
            .filter_map(|e| {
                Some(Sibling {
                    target: e.inst.target.clone(),
                    place_id: e.facts.place_id?,
                    job_id: e.facts.job_id.clone()?,
                })
            })
            .collect();
        for e in entries.iter_mut() {
            let trouble = e.hung()
                || e.mem_high()
                || e.timed
                || matches!(e.inst.state, InstanceState::Disconnected | InstanceState::Exited);
            if !trouble {
                e.rejoin_seen = false;
                e.gave_up = None;
                e.inst.relaunch_problem = None;
            } else if !e.rejoin_seen && !e.inst.held {
                e.rejoin_seen = true;
                if let Some(cause) = e.cause() {
                    let i = &e.inst;
                    let target = i.return_target();
                    if e.facts.reason.as_deref().and_then(reasons::code_of) == Some(reasons::IDLE_KICK) {
                        let last = i.afk_at.map_or_else(
                            || "never".into(),
                            |t| format!("{} min ago", (crate::commands::now_ms() - t) / 60_000),
                        );
                        log::warn!(
                            "instance {} kicked for idling ({}); anti-AFK on for it: {}, its last press: {last}",
                            i.id,
                            reasons::IDLE_KICK,
                            i.anti_afk
                        );
                    }
                    let policy = reasons::policy(e.facts.reason.as_deref());
                    let fallback_place = policy == Policy::ToPlace || e.in_game_at.is_none() || i.rejoins > 0;
                    let public = matches!(
                        target,
                        LaunchTarget::Place { .. }
                            | LaunchTarget::Server { .. }
                            | LaunchTarget::Universe { .. }
                            | LaunchTarget::FollowUser { .. }
                    );
                    let last_server = (cause == CrashKind::Disconnect
                        && e.in_game_at.is_some()
                        && !e.server_private
                        && e.server_seen == e.facts.job_id
                        && public
                        && reasons::same_server_ok(e.facts.reason.as_deref()))
                    .then(|| e.facts.place_id.zip(e.facts.job_id.clone()))
                    .flatten()
                    .map(|(place_id, job_id)| LaunchTarget::Server { place_id, job_id });
                    let rescue = (e.teleport_failed && matches!(cause, CrashKind::Disconnect | CrashKind::Crash))
                        .then(|| rescue_target(&target, e.facts.job_id.as_deref(), &live))
                        .flatten();
                    out.push(Rejoin {
                        from: i.id.clone(),
                        account_id: i.account_id,
                        target,
                        rejoins: i.rejoins + 1,
                        cause,
                        fallback_place,
                        policy,
                        last_server,
                        rescue,
                        outage: cause == CrashKind::Disconnect && reasons::outage(e.facts.reason.as_deref()),
                    });
                }
            }
        }
        out
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rejoin {
    pub from: String,
    pub account_id: i64,
    pub target: LaunchTarget,
    pub rejoins: u32,
    pub cause: CrashKind,
    pub fallback_place: bool,
    pub policy: Policy,
    pub last_server: Option<LaunchTarget>,
    pub rescue: Option<LaunchTarget>,
    pub outage: bool,
}

pub(super) fn rescue_target(target: &LaunchTarget, failed_job: Option<&str>, live: &[Sibling]) -> Option<LaunchTarget> {
    let same: Vec<_> = live.iter().filter(|s| s.target == *target && Some(s.job_id.as_str()) != failed_job).collect();
    let on = |s: &Sibling| same.iter().filter(|o| o.place_id == s.place_id && o.job_id == s.job_id).count();
    let (_, newest_of_most) = same.iter().enumerate().max_by_key(|(n, s)| (on(s), *n))?;
    Some(LaunchTarget::Server { place_id: newest_of_most.place_id, job_id: newest_of_most.job_id.clone() })
}

pub fn wants_rejoin(inst: &Instance, facts: &LogFacts, hung: bool, by_itself: bool) -> Option<CrashKind> {
    if facts.left || facts.replaced {
        return None;
    }
    match inst.state {
        InstanceState::Exited if by_itself => {
            Some(if facts.disconnected { CrashKind::Disconnect } else { CrashKind::Crash })
        }
        InstanceState::Exited => None,
        _ if hung => {
            inst.note.as_deref().is_none_or(|n| n == crate::instances::tracker::hung()).then_some(CrashKind::Hang)
        }
        InstanceState::Disconnected if inst.note.is_none() => Some(CrashKind::Disconnect),
        _ => None,
    }
}
