use super::{Entry, REBIND_MS, STUCK_STRIKES, TELEPORT_MS};
use crate::instances::logwatch::LogFacts;
use crate::instances::reasons;
use crate::model::{CrashKind, Instance, InstanceState, LaunchTarget};

pub fn wrong_account() -> String {
    tr!("Signed in as another account")
}
pub fn challenged() -> String {
    tr!("Roblox wants a human check")
}
pub fn unlock_hint() -> String {
    tr!("Roblox locked it or wants a human check. Open it on roblox.com to unlock it")
}
pub fn auth_failed() -> String {
    tr!("Roblox refused the sign-in (error 403)")
}
pub fn unexpected() -> String {
    tr!("Closed unexpectedly")
}
pub fn hung() -> String {
    tr!("Not responding")
}
pub fn closed() -> String {
    tr!("Closed")
}
pub fn replaced() -> String {
    tr!("Replaced by another Roblox client")
}
pub(super) const WRITER_PROOF_MS: i64 = 150_000;

#[derive(Clone, Debug, PartialEq)]
pub struct Transition {
    pub before: Instance,
    pub after: Instance,
    pub first_game: bool,
    pub reason: Option<String>,
}

pub(super) fn crash_kind(facts: &LogFacts, hung: bool, note: Option<&str>) -> Option<CrashKind> {
    if hung {
        Some(CrashKind::Hang)
    } else if facts.disconnected && !facts.left {
        Some(CrashKind::Disconnect)
    } else if note == Some(&*unexpected()) && !facts.left {
        Some(CrashKind::Crash)
    } else {
        None
    }
}

pub(super) fn may_appear(e: &Entry, now: i64) -> bool {
    let gone_for = |ms| e.died_at.is_some_and(|d| now - d >= ms);
    let home_closed = on_home_page(e) && e.adopted && gone_for(HOME_GONE_MS);
    let closed = e.closing && (e.adopted || e.gone_at.is_some_and(|g| now - g >= BOOTSTRAPPER_GRACE_MS));
    let given_up = gone_for(GONE_WAIT_MS) || now - e.inst.started_at >= REBIND_MS;
    e.in_game_at.is_none() && !closed && !home_closed && !e.facts.replaced && !given_up
}

pub(super) const GONE_WAIT_MS: i64 = if cfg!(target_os = "linux") { 8_000 } else { REBIND_MS };

const BOOTSTRAPPER_GRACE_MS: i64 = 5_000;
pub(super) const HOME_GONE_MS: i64 = 10_000;

fn on_home_page(e: &Entry) -> bool {
    e.inst.target == LaunchTarget::Home
        && e.log.is_some()
        && !e.facts.in_game
        && !e.facts.teleporting
        && e.facts.job_id.is_none()
}

fn left_for_home_page(e: &Entry) -> bool {
    e.inst.target == LaunchTarget::Home
        && e.facts.left
        && !e.facts.teleporting
        && !reasons::taken_elsewhere(e.facts.reason.as_deref())
}

pub(super) fn forget_game(e: &mut Entry) {
    let facts = &mut e.facts;
    (facts.in_game, facts.disconnected, facts.left, facts.reason) = (false, false, false, None);
    (facts.place_id, facts.job_id) = (None, None);
    (e.inst.place_id, e.inst.job_id, e.server_seen) = (None, None, None);
}

pub(super) fn settle(e: &mut Entry, now: i64) -> Option<CrashKind> {
    if e.facts.in_game && e.in_game_at.is_none() {
        e.in_game_at = Some(now);
    }
    if !e.facts.teleporting {
        e.teleport_at = None;
        if !e.facts.in_game {
            e.teleport_failed = false;
        }
    } else if now - *e.teleport_at.get_or_insert(now) >= TELEPORT_MS {
        log::info!("instance {}: its teleport didn't reach a game in {} s", e.inst.id, TELEPORT_MS / 1000);
        e.facts.teleporting = false;
        e.teleport_at = None;
        e.teleport_failed = true;
    }
    if e.stuck_strikes >= STUCK_STRIKES && !e.facts.disconnected {
        e.facts.disconnected = true;
        e.facts.reason = Some(reasons::STUCK.into());
    }
    if left_for_home_page(e) {
        forget_game(e);
    }
    let home = on_home_page(e);
    let written = !e.closing && e.writer_at.is_some_and(|w| now - w < WRITER_PROOF_MS);
    let ended = !e.alive && !may_appear(e, now) && !written;
    let (mut state, mut note) = state_of(&e.facts, e.log.is_some(), ended, e.closing, e.expected_user);
    if home && ended {
        note = note.map(|n| if n == unexpected() { closed() } else { n });
    } else if home {
        state = InstanceState::AtHome;
    }
    let crash = match ended {
        true if e.closing && e.mem_restart => Some(CrashKind::Mem),
        true if e.closing && e.timed_restart => Some(CrashKind::Timed),
        true if home && !e.closing => None,
        true => crash_kind(&e.facts, e.hung(), note.as_deref()),
        false => None,
    };
    e.inst.sign_in_problem =
        note.as_ref().is_some_and(|n| *n == wrong_account() || *n == challenged() || *n == auth_failed());
    if !ended && e.hung() && note.is_none() {
        note = Some(hung());
    }
    if let Some(g) = e.gave_up.as_ref().filter(|_| !e.closing) {
        note = Some(g.clone());
    }
    e.by_itself = ended && note.as_deref() == Some(&*unexpected());
    e.inst.state = state;
    e.inst.note = note;
    e.inst.advice = matches!(state, InstanceState::Disconnected | InstanceState::Exited)
        .then_some(e.facts.reason.as_deref())
        .flatten()
        .and_then(reasons::advice);
    if matches!(state, InstanceState::Starting | InstanceState::Joining) {
        e.loading_since.get_or_insert(now);
    } else {
        e.loading_since = None;
    }
    if e.facts.place_id.is_some() {
        e.inst.place_id = e.facts.place_id;
    }
    if e.facts.job_id.is_some() {
        e.inst.job_id.clone_from(&e.facts.job_id);
    }
    if e.facts.adapter.is_some() {
        e.inst.gpu_adapter.clone_from(&e.facts.adapter);
    }
    if ended {
        e.inst.ended_at = Some(now);
    }
    crash
}

pub(super) fn state_of(
    facts: &LogFacts,
    bound: bool,
    ended: bool,
    closing: bool,
    expected_user: Option<i64>,
) -> (InstanceState, Option<String>) {
    let problem = if facts.replaced {
        Some(replaced())
    } else if matches!((facts.user_id, expected_user), (Some(got), Some(want)) if got != want) {
        Some(wrong_account())
    } else if facts.challenged {
        Some(challenged())
    } else if facts.auth_failed {
        Some(auth_failed())
    } else {
        None
    };
    if ended {
        let note = if closing { closed() } else { problem.unwrap_or_else(unexpected) };
        return (InstanceState::Exited, Some(note));
    }
    let state = if facts.teleporting {
        InstanceState::Joining
    } else if facts.disconnected {
        InstanceState::Disconnected
    } else if facts.in_game {
        InstanceState::InGame
    } else if bound {
        InstanceState::Joining
    } else {
        InstanceState::Starting
    };
    (state, problem)
}
