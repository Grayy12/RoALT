mod clients;
mod closing;
mod following;
mod history;
mod layout;
mod persistence;
mod relaunch;
mod run_loop;
mod state;

#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::{Mutex, MutexGuard};
use std::time::Instant;

use persistence::Saved;
use relaunch::wants_rejoin;

use super::logwatch::LogFacts;
use super::metrics::MEM_STRIKES;
use super::process::{self, ProcInfo, UNREAD_START};
use crate::model::{CrashKind, Instance, InstanceState, LaunchInfo, LaunchTarget, Limits};

pub use clients::{Seen, StatusCounts};
pub use following::LOG_SKEW_SECS;
pub use history::Ended;
pub use layout::{SPOTS_KEY, frame_size, layout_area, layout_batch_done};
pub use relaunch::Rejoin;
pub use state::{Transition, auth_failed, challenged, closed, hung, replaced, unexpected, unlock_hint, wrong_account};

const REBIND_MS: i64 = 120_000;
const TELEPORT_MS: i64 = 60_000;
const STUCK_STRIKES: u32 = 2;
const HANG_POLLS: u32 = 30;

pub struct Tracker {
    inner: Mutex<Vec<Entry>>,
    claimed: Mutex<Vec<i64>>,
    crashes: Mutex<Vec<Ended>>,
    unsaved_play: Mutex<Vec<(i64, i64, i64)>>,
    unsaved_servers: Mutex<Vec<(i64, crate::model::ServerVisit)>>,
    persisted: Mutex<Vec<Saved>>,
    slots: Mutex<Vec<i64>>,
    slots_pending: Mutex<Vec<i64>>,
    keep_spots: AtomicBool,
    spots_saved: Mutex<Vec<i64>>,
    fit_n: AtomicUsize,
    pub(crate) layout_gen: AtomicUsize,
    client_checks: Mutex<Vec<(u32, Option<u64>, Instant)>>,
    last_timed: Mutex<Option<i64>>,
}

pub struct Claim<'a> {
    tracker: &'a Tracker,
    account_id: i64,
}

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        self.tracker.claimed.lock().unwrap_or_else(|e| e.into_inner()).retain(|&a| a != self.account_id);
    }
}

#[derive(Clone)]
struct Entry {
    inst: Instance,
    btid: i64,
    start_time: Option<u64>,
    adopted: bool,
    alive: bool,
    log: Option<PathBuf>,
    offset: u64,
    facts: LogFacts,
    expected_user: Option<i64>,
    user_checked: bool,
    closing: bool,
    in_game_at: Option<i64>,
    hung_polls: u32,
    gave_up: Option<String>,
    relaunching: Option<i64>,
    relaunch_at: Option<i64>,
    gone_at: Option<i64>,
    died_at: Option<i64>,
    writer_at: Option<i64>,
    unreadable_said: bool,
    rejoin_seen: bool,
    teleport_at: Option<i64>,
    teleport_failed: bool,
    loading_since: Option<i64>,
    server_seen: Option<String>,
    server_private: bool,
    mem_strikes: u32,
    mem_mb: u64,
    mem_restart: bool,
    timed: bool,
    restart_at: Option<i64>,
    timed_restart: bool,
    session_at: i64,
    window_seen: bool,
    log_warned: bool,
    played: Played,
    by_itself: bool,
    log_grew_at: i64,
    stuck_strikes: u32,
    stuck_checked_at: i64,
}

#[derive(Clone, Default, Debug)]
struct Played {
    place: Option<i64>,
    ms: i64,
    tick: Option<i64>,
}

impl Entry {
    fn live(&self) -> bool {
        self.inst.state != InstanceState::Exited || self.relaunching.is_some()
    }

    fn new(inst: Instance, btid: i64, start_time: Option<u64>, adopted: bool) -> Entry {
        Entry {
            session_at: inst.started_at,
            log_grew_at: inst.started_at,
            inst,
            btid,
            start_time,
            adopted,
            alive: true,
            log: None,
            offset: 0,
            facts: LogFacts::default(),
            expected_user: None,
            user_checked: false,
            closing: false,
            in_game_at: None,
            hung_polls: 0,
            gave_up: None,
            relaunching: None,
            relaunch_at: None,
            gone_at: None,
            died_at: None,
            writer_at: None,
            unreadable_said: false,
            rejoin_seen: false,
            teleport_at: None,
            teleport_failed: false,
            loading_since: None,
            server_seen: None,
            server_private: false,
            mem_strikes: 0,
            mem_mb: 0,
            mem_restart: false,
            timed: false,
            restart_at: None,
            timed_restart: false,
            window_seen: false,
            log_warned: false,
            played: Played::default(),
            by_itself: false,
            stuck_strikes: 0,
            stuck_checked_at: 0,
        }
    }

    fn hung(&self) -> bool {
        self.hung_polls >= HANG_POLLS
    }

    fn mem_high(&self) -> bool {
        self.mem_strikes >= MEM_STRIKES
    }

    fn stop_relaunch(&mut self) {
        (self.relaunching, self.relaunch_at) = (None, None);
        self.inst.relaunching = false;
        self.inst.relaunch_problem = None;
    }

    fn cause(&self) -> Option<CrashKind> {
        if self.inst.held {
            return None;
        }
        wants_rejoin(&self.inst, &self.facts, self.hung(), self.by_itself).or_else(|| {
            let runs = self.inst.state != InstanceState::Exited && self.inst.note.is_none();
            if runs && self.mem_high() {
                Some(CrashKind::Mem)
            } else {
                (runs && self.timed).then_some(CrashKind::Timed)
            }
        })
    }
}

impl Tracker {
    pub fn new() -> Tracker {
        Tracker {
            inner: Mutex::new(Vec::new()),
            claimed: Mutex::new(Vec::new()),
            crashes: Mutex::new(Vec::new()),
            unsaved_play: Mutex::new(Vec::new()),
            unsaved_servers: Mutex::new(Vec::new()),
            persisted: Mutex::new(Vec::new()),
            slots: Mutex::new(Vec::new()),
            slots_pending: Mutex::new(Vec::new()),
            keep_spots: AtomicBool::new(false),
            spots_saved: Mutex::new(Vec::new()),
            fit_n: AtomicUsize::new(0),
            layout_gen: AtomicUsize::new(0),
            client_checks: Mutex::new(Vec::new()),
            last_timed: Mutex::new(None),
        }
    }

    fn entries(&self) -> MutexGuard<'_, Vec<Entry>> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn register(&self, info: &LaunchInfo, target: LaunchTarget) -> Instance {
        self.add(info, target, false)
    }

    pub fn register_played(&self, info: &LaunchInfo, target: LaunchTarget) -> Instance {
        self.add(info, target, true)
    }

    fn add(&self, info: &LaunchInfo, target: LaunchTarget, window_seen: bool) -> Instance {
        let inst = Instance {
            id: uuid::Uuid::new_v4().to_string(),
            account_id: info.account_id,
            pid: info.pid,
            state: InstanceState::Starting,
            target,
            place_id: info.place_id,
            job_id: None,
            started_at: info.started_at,
            ended_at: None,
            via_bootstrapper: info.via_bootstrapper,
            note: None,
            rejoins: 0,
            limits: Default::default(),
            anti_afk: true,
            afk_at: None,
            throttled: false,
            micro: false,
            fps_cap: info.fps_cap,
            fps_in_force: info.fps_in_force,
            fps_source: info.fps_source,
            relaunching: false,
            relaunch_problem: None,
            sign_in_problem: false,
            micro_size: None,
            applied_limits: Limits::default(),
            held: false,
            advice: None,
            next: Vec::new(),
            universe_id: info.universe_id,
            gpu: info.gpu,
            gpu_adapter: None,
            tuned: None,
        };
        let mut entries = self.entries();
        for e in entries.iter_mut().filter(|e| e.inst.account_id == info.account_id) {
            e.inst.relaunch_problem = None;
        }
        let mut e = Entry::new(inst.clone(), info.browser_tracker_id, info.pid_start, !info.via_bootstrapper);
        e.window_seen = window_seen;
        entries.push(e);
        inst
    }

    pub fn claim(&self, account_id: i64) -> Option<Claim<'_>> {
        let mut claimed = self.claimed.lock().unwrap_or_else(|e| e.into_inner());
        if claimed.contains(&account_id) || self.has_live_client(account_id) {
            return None;
        }
        claimed.push(account_id);
        Some(Claim { tracker: self, account_id })
    }
}

fn client_of(e: &Entry) -> Option<(u32, u64)> {
    (e.adopted && e.alive).then_some((e.inst.pid, e.start_time?)).filter(|&(_, t0)| t0 != UNREAD_START)
}

struct Sibling {
    target: LaunchTarget,
    place_id: i64,
    job_id: String,
}

impl Default for Tracker {
    fn default() -> Self {
        Self::new()
    }
}

trait Procs {
    fn start_time(&self, pid: u32) -> Option<u64>;
    fn roblox(&self) -> Vec<ProcInfo>;
    fn hung(&self, pid: u32) -> bool;
    fn unreadable_client(&self, pid: u32) -> bool;
    fn client_under(&self, _launcher: u32) -> Option<ProcInfo> {
        None
    }
}

struct Live;

impl Procs for Live {
    fn start_time(&self, pid: u32) -> Option<u64> {
        process::start_time(pid)
    }

    fn roblox(&self) -> Vec<ProcInfo> {
        process::roblox_processes()
    }

    fn hung(&self, pid: u32) -> bool {
        process::hung(pid)
    }

    fn unreadable_client(&self, pid: u32) -> bool {
        process::unreadable_client(pid)
    }

    #[cfg(target_os = "linux")]
    fn client_under(&self, launcher: u32) -> Option<ProcInfo> {
        process::client_under(launcher)
    }
}
