mod baseline;
mod decisions;
mod find_limit;
mod learned;
mod lease;
mod protect;
mod quick_check;
mod sampling;
mod status;
mod suggestions;

#[cfg(test)]
mod tests;

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use baseline::Seen;
use decisions::{Cause, DecisionKind};
use protect::Exempt;
use quick_check::CheckVerdict;
use sampling::{AltIn, Input, MainState};
use status::{FrameSecond, TunerPhase};
use suggestions::TunerSuggestion;

use super::costs::{Model, Power, Room, Steady};
use super::frames::Block;
use crate::model::{FpsSource, TunerMode};

pub use decisions::{TunerDecision, keep};
pub use find_limit::{RampEnd, RampLaunch, RampPlan, ramp};
#[cfg(all(windows, test))]
pub(crate) use lease::restore_leased;
pub use lease::{lease_release, lease_set, spawn_lease, stamp, take_touched};
pub use protect::Levels;
#[cfg(test)]
pub use protect::Lv;
pub use sampling::{client_why, tick};
pub use status::{FrameWhy, Tuned, TunerBrief, TunerStatus, load};
pub use suggestions::{SuggestionChoice, TunerPick};

const BLOCK_S: f64 = 2.0;
const BLOCK_MS: f64 = 2_000.0;
const MIN_PRESENTING: u32 = 3;
const GAIN: f64 = 0.10;
const HOLD: Duration = Duration::from_secs(15);
const TICK_GAP: Duration = Duration::from_secs(3);
const HOT_PCT: f64 = 90.0;
const COOL_PCT: f64 = 75.0;
const BINDS: f64 = 0.9;
const GPU_FULL: f64 = 95.0;
const LOAD_GPU_AGE: Duration = Duration::from_secs(10);
const STALE_AFTER: Duration = Duration::from_secs(20);
const RUN_PHASES: usize = 5;
const RUN_PHASE: Duration = Duration::from_secs(10);
const MB: f64 = 1024.0 * 1024.0;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Usual {
    avg: f64,
    tail: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mark {
    Smooth,
    Okay,
    Bad(Cause),
    Stalled,
}

struct Judged {
    start: Instant,
    block: Block,
    mark: Option<Mark>,
}

impl Judged {
    fn bad(&self) -> bool {
        matches!(self.mark, Some(Mark::Bad(_) | Mark::Stalled))
    }

    fn tail(&self) -> f64 {
        if self.block.frames < MIN_PRESENTING { BLOCK_MS } else { self.block.tail_ms }
    }

    fn fps(&self) -> f64 {
        f64::from(self.block.frames) / BLOCK_S
    }
}

fn floor_of(threads: u32) -> u8 {
    40u32.div_ceil(threads.max(1)).clamp(2, 100) as u8
}

fn cap_at(pre: f64, level: u8, floor: u8) -> u8 {
    let k = if level >= 3 { 0.5 } else { 0.75 };
    ((k * pre).ceil().clamp(1.0, 100.0) as u8).max(floor)
}

#[derive(Default)]
struct Alt {
    account_id: i64,
    level: u8,
    top: u8,
    pre: Option<f64>,
    seen: VecDeque<(Instant, f64)>,
    pinned: Option<Instant>,
    eased: Option<Instant>,
    refused: bool,
    exempt: Option<Exempt>,
}

impl Alt {
    fn eligible(&self) -> bool {
        self.exempt.is_none()
    }

    fn cap(&self, floor: u8) -> Option<u8> {
        self.pre.filter(|_| self.level >= 2).map(|p| cap_at(p, self.level, floor))
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Step {
    id: String,
    from: u8,
    to: u8,
}

#[derive(Clone, Copy)]
struct Check {
    at: Instant,
    before: f64,
    round: u8,
    decision: i64,
}

struct Run {
    began: Instant,
    at: Instant,
    phase: usize,
    skip: bool,
    tails: [Vec<f64>; RUN_PHASES],
    fleet: Vec<String>,
    frozen: Vec<String>,
    unfrozen: Vec<i64>,
}

impl Run {
    fn freezing(&self) -> bool {
        self.phase % 2 == 1
    }
}

struct Ran {
    verdict: CheckVerdict,
    cost: Option<f64>,
    spread: Option<f64>,
    means: Option<(f64, f64)>,
}

enum Stage {
    Next,
    Launching,
    Settle { id: String, began: Instant, since: Option<Instant> },
    Measure { id: String, since: Instant },
}

struct Ramp {
    accounts: Vec<i64>,
    picks: Vec<Option<TunerPick>>,
    next: usize,
    stage: Stage,
    fleet: Vec<String>,
    ours: Vec<String>,
    seen: Vec<String>,
    best: HashMap<String, u8>,
    fit: u8,
    applied: Option<TunerPick>,
    close_last: bool,
    failed: Option<RampEnd>,
    bad: Option<Instant>,
    hot: Option<Instant>,
    gpu: Option<Instant>,
}

pub struct TunerCore {
    mode: TunerMode,
    main_account: Option<i64>,
    phase: TunerPhase,
    cpu_only: Option<FrameWhy>,
    alts: HashMap<String, Alt>,
    floor: u8,
    stack: Vec<Step>,
    blocks: VecDeque<Judged>,
    learn: VecDeque<(Instant, f64, f64)>,
    usual: Option<Usual>,
    recent: VecDeque<(Instant, f64)>,
    last_bad: Option<Instant>,
    check: Option<Check>,
    lockout: Option<Instant>,
    hold: Duration,
    next_ease: Option<Instant>,
    last_ease: Option<(Instant, Step)>,
    releases: VecDeque<Instant>,
    budget: VecDeque<Instant>,
    rate_frozen: Option<Instant>,
    last_step: Option<Instant>,
    levels_at: Option<Instant>,
    valid_at: Option<Instant>,
    valid_run: u8,
    hot: Option<Instant>,
    cool: Option<Instant>,
    seen: Option<Seen>,
    decisions: VecDeque<TunerDecision>,
    fresh: Vec<TunerDecision>,
    next_id: i64,
    at_ms: i64,
    acted: bool,
    run: Option<Run>,
    asked: bool,
    outside: Option<CheckVerdict>,
    warm_ok: bool,
    ramp: Option<Ramp>,
    ramp_over: Option<Option<String>>,
}

impl TunerCore {
    pub fn new() -> TunerCore {
        TunerCore {
            mode: TunerMode::Off,
            main_account: None,
            phase: TunerPhase::Off,
            cpu_only: None,
            alts: HashMap::new(),
            floor: floor_of(1),
            stack: Vec::new(),
            blocks: VecDeque::new(),
            learn: VecDeque::new(),
            usual: None,
            recent: VecDeque::new(),
            last_bad: None,
            check: None,
            lockout: None,
            hold: HOLD,
            next_ease: None,
            last_ease: None,
            releases: VecDeque::new(),
            budget: VecDeque::new(),
            rate_frozen: None,
            last_step: None,
            levels_at: None,
            valid_at: None,
            valid_run: 0,
            hot: None,
            cool: None,
            seen: None,
            decisions: VecDeque::new(),
            fresh: Vec::new(),
            next_id: 1,
            at_ms: 0,
            acted: false,
            run: None,
            asked: false,
            outside: None,
            warm_ok: true,
            ramp: None,
            ramp_over: None,
        }
    }

    pub fn step(&mut self, inp: &Input, now: Instant) -> Vec<TunerDecision> {
        self.acted = false;
        self.at_ms = inp.at_ms;
        let gap = self.last_step.is_some_and(|t| now.saturating_duration_since(t) > TICK_GAP);
        self.last_step = Some(now);
        match self.ramp.is_some() {
            true => self.ramp_guard(inp, gap, now),
            false => self.run_guard(inp, gap, now),
        }
        let mode = if self.ramp.is_some() && inp.mode == TunerMode::Watch { TunerMode::Auto } else { inp.mode };
        if mode != self.mode {
            self.reset(now);
            self.mode = mode;
        }
        if inp.main_account != self.main_account {
            self.reset(now);
            self.forget();
            self.main_account = inp.main_account;
        }
        let why = match inp.main {
            _ if inp.mode == TunerMode::Off => return self.settle(TunerPhase::Off, now),
            MainState::NoMain => return self.settle(TunerPhase::NoMain, now),
            MainState::NotRunning => return self.settle(TunerPhase::MainNotRunning, now),
            MainState::Held => {
                if self.phase != TunerPhase::MainHeld {
                    self.info(self.decision(DecisionKind::Paused));
                }
                return self.settle(TunerPhase::MainHeld, now);
            }
            MainState::Running(why) => why,
        };
        if inp.stale {
            self.reset(now);
        }
        self.sync_alts(inp, now);
        self.relearn_on_change(inp);
        if self.usual.is_none()
            && self.warm_ok
            && let Some((avg, tail)) = inp.warm
        {
            (self.usual, self.warm_ok) = (Some(Usual { avg, tail }), false);
        }
        if gap || inp.stale || matches!(why, FrameWhy::Loading | FrameWhy::Minimized | FrameWhy::Hung) {
            self.valid_at = Some(now);
            self.phase = if why == FrameWhy::Loading { TunerPhase::MainLoading } else { self.phase_now(now) };
            return std::mem::take(&mut self.fresh);
        }
        if self.any_level() && !self.alts.values().any(Alt::eligible) {
            self.reset(now);
        }
        let fresh = self.take_block(inp, why, now);
        if std::mem::take(&mut self.asked) {
            self.start_run(inp, now);
        }
        if self.run.is_some() {
            let tail = fresh.and(self.blocks.back()).map(Judged::tail);
            self.run_step(inp, tail, now);
            self.phase = self.phase_now(now);
            return std::mem::take(&mut self.fresh);
        }
        self.cpu_only_entry(why, now);
        if self.ramp.is_some() {
            self.ramp_step(inp, fresh, now);
        }
        let (trigger, severe) = match self.cpu_only {
            Some(_) => (self.cpu_hot(inp.cpu_pct, now), false),
            None => {
                let trigger = fresh == Some(true) && self.blocks.iter().rev().take(3).filter(|j| j.bad()).count() >= 2;
                (trigger, trigger && self.severe())
            }
        };
        if self.rate_frozen.is_none_or(|t| now >= t) {
            self.rate_frozen = None;
            self.act(inp, trigger, severe, now);
        }
        if fresh.is_some() && self.ramp.is_none() {
            self.shift(now);
            self.learn(inp, now);
        }
        self.phase = self.phase_now(now);
        std::mem::take(&mut self.fresh)
    }

    fn settle(&mut self, phase: TunerPhase, now: Instant) -> Vec<TunerDecision> {
        self.reset(now);
        self.valid_at = None;
        self.phase = phase;
        std::mem::take(&mut self.fresh)
    }

    fn reset(&mut self, now: Instant) {
        if self.any_level() {
            self.levels_at = Some(now);
        }
        for a in self.alts.values_mut() {
            (a.level, a.pinned) = (0, None);
        }
        self.stack.clear();
        (self.check, self.next_ease, self.last_ease, self.lockout) = (None, None, None, None);
    }

    fn forget(&mut self) {
        self.usual = None;
        self.learn.clear();
        self.recent.clear();
        self.blocks.clear();
        self.seen = None;
        self.warm_ok = true;
    }

    fn any_level(&self) -> bool {
        self.alts.values().any(|a| a.level > 0)
    }

    fn phase_now(&mut self, now: Instant) -> TunerPhase {
        if !self.locked(now) {
            self.lockout = None;
        }
        match () {
            _ if self.run.is_some() => TunerPhase::Checking,
            _ if self.ramp.is_some() => TunerPhase::Ramping,
            _ if self.lockout.is_some() => TunerPhase::NotAlts,
            _ if self.any_level() && (self.check.is_some() || !self.calm(now)) => TunerPhase::Protecting,
            _ if self.any_level() => TunerPhase::Easing,
            _ if self.usual.is_none() && self.cpu_only.is_none() => TunerPhase::Learning,
            _ if !self.alts.values().any(Alt::eligible) => TunerPhase::NoAlts,
            _ => TunerPhase::Steady,
        }
    }
}

fn secs(d: Duration) -> u8 {
    d.as_secs().min(255) as u8
}

impl Default for TunerCore {
    fn default() -> Self {
        Self::new()
    }
}

struct MainLive {
    instance_id: String,
    pid: u32,
    cap: Option<u16>,
    source: FpsSource,
    why: FrameWhy,
}

#[derive(Default)]
struct Live {
    cpu: HashMap<String, (u64, Instant, u64)>,
    cpu_at: Option<Instant>,
    battery: Option<bool>,
    battery_at: Option<Instant>,
    version: Option<(u32, Option<String>)>,
    gpu_slow: bool,
    history: VecDeque<FrameSecond>,
    main: Option<MainLive>,
    steady: Steady,
    power: Option<Power>,
    room: Option<Room>,
    room_at: Option<Instant>,
    observed: Option<Instant>,
    alt_mb: Option<f64>,
    suggestion: Option<TunerSuggestion>,
    suggested: Option<String>,
    choppy: crate::discord::ChoppyGate,
}

#[derive(Default)]
struct Store {
    model: Option<Model>,
    dirty: bool,
    saved: Option<Instant>,
    new_hardware: bool,
}

pub struct Tuner {
    live: Mutex<Live>,
    core: Mutex<TunerCore>,
    levels: Mutex<Arc<Levels>>,
    store: Mutex<Store>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Tuner {
    pub fn new() -> Tuner {
        Tuner {
            live: Mutex::default(),
            core: Mutex::new(TunerCore::new()),
            levels: Mutex::default(),
            store: Mutex::default(),
        }
    }
}

impl Default for Tuner {
    fn default() -> Self {
        Self::new()
    }
}

fn only_adapter() -> Option<&'static str> {
    static ONLY: OnceLock<Option<String>> = OnceLock::new();
    ONLY.get_or_init(|| super::gpu::adapter().map(|a| a.0)).as_deref()
}

fn on_battery() -> Option<bool> {
    crate::platform::on_ac_power().map(|ac| !ac)
}

type Readings = HashMap<String, (Option<f64>, super::metrics::Reading)>;

struct RoomAt<'a> {
    model: Option<&'a Model>,
    power: Power,
    readings: &'a Readings,
    alts: &'a [AltIn],
    main: Option<&'a str>,
    main_account: Option<i64>,
    threads: u32,
    at_ms: i64,
}
