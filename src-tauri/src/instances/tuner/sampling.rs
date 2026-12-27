use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use super::decisions::{DecisionKind, Relearn, TunerDecision, keep};
use super::find_limit::RampEnd;
use super::lease::{STALE, lease_freeze};
use super::protect::{Exempt, exempt_of};
use super::status::{FrameSecond, FrameWhy, TunerPhase};
use super::suggestions::{room_now, suggest};
use super::{
    Judged, LOAD_GPU_AGE, MB, MainLive, Readings, RoomAt, TICK_GAP, TunerCore, lock, on_battery, only_adapter,
};
use crate::instances::costs::{self, BucketKey, FpsBucket, Power, Sample, Window};
use crate::instances::frames::Block;
use crate::instances::metrics;
use crate::instances::process;
use crate::model::{FrameTiming, Gpu, GpuAdapter, Settings, TunerAim, TunerMode};

const HISTORY: usize = 120;
const LOG_NEAR_MS: i64 = 5_000;
const NO_DXGI_MS: i64 = 30_000;
const CPU_FAST: Duration = Duration::from_secs(2);
const CPU_SLOW: Duration = Duration::from_secs(10);
const GPU_FAST: Duration = Duration::from_secs(2);
const GPU_SLOWER: Duration = Duration::from_secs(4);
const GPU_COLLECT_SLOW: Duration = Duration::from_millis(20);
const POWER_EVERY: Duration = Duration::from_secs(10);
const OWN_QUIET_PCT: f64 = 5.0;
const SAVE_EVERY: Duration = Duration::from_secs(60);
const RAMP_COMMIT: f64 = 0.85;
const RAMP_AVAIL: f64 = 1.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MainState {
    NoMain,
    NotRunning,
    Held,
    Running(FrameWhy),
}

#[derive(Clone, Debug)]
pub struct AltIn {
    pub id: String,
    pub account_id: i64,
    pub exempt: Option<Exempt>,
    pub cpu_pct: Option<f64>,
    pub uncapped: bool,
    pub ready: bool,
}

#[derive(Clone, Debug, Default)]
pub struct GpuIn {
    pub main_pct: f64,
    pub alts: HashMap<String, f64>,
}

#[derive(Clone, Debug)]
pub struct Input {
    pub mode: TunerMode,
    pub aim: TunerAim,
    pub at_ms: i64,
    pub main_account: Option<i64>,
    pub main: MainState,
    pub alts: Vec<AltIn>,
    pub block: Option<Block>,
    pub cpu_pct: Option<f64>,
    pub alt_loading: bool,
    pub battery: Option<bool>,
    pub fps_cap: Option<u16>,
    pub version: Option<String>,
    pub log_event: bool,
    pub stale: bool,
    pub gpu: Option<GpuIn>,
    pub threads: u32,
    pub warm: Option<(f64, f64)>,
    pub ram_full: bool,
}

impl TunerCore {
    pub(super) fn held_all(&self, now: Instant) -> bool {
        let mut free = self.alts.values().filter(|a| a.eligible()).peekable();
        self.mode == TunerMode::Auto
            && self.phase == TunerPhase::Protecting
            && self.cpu_only.is_none()
            && !self.calm(now)
            && free.peek().is_some()
            && free.all(|a| a.level >= a.top)
    }

    fn usual_now(&self) -> Option<(f64, f64)> {
        self.usual.map(|u| (u.avg, u.tail))
    }
}

pub(super) fn gave_up(was_ramping: bool, decisions: &[TunerDecision]) -> bool {
    !was_ramping && decisions.iter().any(|d| d.kind == DecisionKind::NotAlts && !d.would)
}

fn gpu_of(usage: &crate::instances::gpu::Usage, pid: u32, pair: Option<&[GpuAdapter; 2]>) -> BTreeMap<String, f64> {
    let Some(adapters) = usage.adapters.as_ref() else { return BTreeMap::new() };
    match pair {
        Some(pair) => {
            pair.iter().filter_map(|a| Some((a.name.clone(), *adapters.get(&a.luid)?.by_pid.get(&pid)?))).collect()
        }
        None => only_adapter()
            .zip(adapters.values().filter_map(|a| a.by_pid.get(&pid).copied()).reduce(f64::max))
            .map(|(name, pct)| (name.to_owned(), pct))
            .into_iter()
            .collect(),
    }
}

pub fn client_why(pid: u32, hung: bool, loads: bool, in_game_at: Option<i64>, now_ms: i64) -> Option<FrameWhy> {
    match crate::instances::frames::status() {
        FrameTiming::Idle => None,
        FrameTiming::NeedsAccess | FrameTiming::SignOut => Some(FrameWhy::NoAccess),
        FrameTiming::Failed => Some(FrameWhy::Off),
        FrameTiming::On => Some(main_why(true, pid, hung, loads, in_game_at, now_ms).0),
    }
}

fn main_why(timing: bool, pid: u32, hung: bool, loads: bool, in_game_at: Option<i64>, now_ms: i64) -> (FrameWhy, bool) {
    if hung || process::hung(pid) {
        return (FrameWhy::Hung, false);
    }
    if loads {
        return (FrameWhy::Loading, false);
    }
    if process::main_window(pid).is_some_and(|(_, iconic)| iconic) {
        return (FrameWhy::Minimized, false);
    }
    if !timing {
        return (FrameWhy::Off, false);
    }
    match crate::instances::frames::status() {
        FrameTiming::On if crate::instances::frames::ever_presented(pid) => (FrameWhy::Ok, true),
        FrameTiming::On if in_game_at.is_some_and(|t| now_ms - t >= NO_DXGI_MS) => (FrameWhy::NoDxgi, false),
        FrameTiming::On => (FrameWhy::Ok, false),
        FrameTiming::NeedsAccess | FrameTiming::SignOut => (FrameWhy::NoAccess, false),
        FrameTiming::Idle | FrameTiming::Failed => (FrameWhy::Off, false),
    }
}

#[derive(Clone, Debug, Default)]
pub struct Ticked {
    pub view: bool,
    pub costs: bool,
    pub alerts: Vec<(Option<i64>, crate::discord::Event)>,
}

pub fn tick(s: &crate::App, v: &Settings, tick: u64) -> Ticked {
    let now = Instant::now();
    let at_ms = crate::commands::now_ms();
    let stale = STALE.swap(false, Ordering::AcqRel);
    let mode = v.tuner.mode;
    let main_account = match mode {
        TunerMode::Off => None,
        _ => s.db.main_account().unwrap_or_else(|e| {
            log::debug!("tuner: could not read the main account: {e}");
            None
        }),
    };
    let seen = if mode == TunerMode::Off { Vec::new() } else { s.tracker.seen(at_ms) };
    let main = seen.iter().filter(|c| Some(c.account_id) == main_account).min_by_key(|c| c.held);
    let threads = crate::commands::performance::cores();
    let (state, presenting) = match (main_account, main) {
        (None, _) => (MainState::NoMain, false),
        (Some(_), None) => (MainState::NotRunning, false),
        (_, Some(m)) if m.held => (MainState::Held, false),
        (_, Some(m)) => {
            let (why, presenting) = main_why(v.frame_timing, m.pid, m.hung, m.loads, m.in_game_at, at_ms);
            (MainState::Running(why), presenting)
        }
    };
    let main = main.filter(|_| matches!(state, MainState::Running(_)));
    let (fast, ramping) = {
        let core = lock(&s.tuner.core);
        (
            core.phase == TunerPhase::Protecting || core.asked || core.run.is_some() || core.ramp.is_some(),
            core.ramp.is_some(),
        )
    };
    let full_quality = if seen.is_empty() { Vec::new() } else { crate::instances::limits::played(s) };
    let front = if seen.is_empty() { None } else { process::foreground_pid() };
    let uncapped = s.limiter.uncapped();
    let benching = crate::bench::run::running();
    let mut live_guard = lock(&s.tuner.live);
    let live = &mut *live_guard;
    let read_cpu = !seen.is_empty()
        && live.cpu_at.is_none_or(|t| now.saturating_duration_since(t) >= if fast { CPU_FAST } else { CPU_SLOW });
    if read_cpu {
        live.cpu_at = Some(now);
    }
    let readings: Readings = match read_cpu {
        false => HashMap::new(),
        true => seen
            .iter()
            .filter_map(|c| {
                let r = metrics::read(c.pid, c.t0)?;
                let prev = live.cpu.insert(c.id.clone(), (c.t0, now, r.cpu)).filter(|p| p.0 == c.t0);
                let pct = prev.and_then(|p| {
                    let secs = now.saturating_duration_since(p.1).as_secs_f64();
                    (secs > 0.0).then(|| {
                        (r.cpu.saturating_sub(p.2) as f64 / 1e7 / secs / f64::from(threads) * 100.0).min(100.0)
                    })
                });
                Some((c.id.clone(), (pct, r)))
            })
            .collect(),
    };
    let alts: Vec<AltIn> = seen
        .iter()
        .filter(|c| Some(c.account_id) != main_account)
        .map(|c| AltIn {
            id: c.id.clone(),
            account_id: c.account_id,
            exempt: exempt_of(
                c.held,
                full_quality.contains(&c.account_id),
                c.loads,
                c.hung,
                front == Some(c.pid),
                &c.limits,
            )
            .or(benching.then_some(Exempt::Bench)),
            cpu_pct: readings.get(&c.id).and_then(|r| r.0),
            uncapped: uncapped.contains(&c.id),
            ready: c.in_game_at.is_some() && !c.loads,
        })
        .collect();
    let measured_mb: Vec<f64> =
        alts.iter().filter_map(|a| readings.get(&a.id)).map(|r| r.1.private as f64 / MB).collect();
    if !measured_mb.is_empty() {
        live.alt_mb = Some(crate::performance::client_cost(&measured_mb));
    }
    let per = live.alt_mb.unwrap_or_else(|| crate::performance::client_cost(&[]));
    let ram_full = ramping
        && metrics::pressure().is_some_and(|p| {
            p.commit_mb as f64 > RAMP_COMMIT * p.limit_mb as f64 && (p.avail_mb as f64) < RAMP_AVAIL * per
        });
    live.cpu.retain(|id, _| seen.iter().any(|c| c.id == *id));
    if !seen.is_empty() && live.battery_at.is_none_or(|t| now.saturating_duration_since(t) >= POWER_EVERY) {
        live.battery_at = Some(now);
        live.battery = on_battery().or(live.battery);
    }
    let version = main.map(|m| {
        if live.version.as_ref().is_none_or(|v| v.0 != m.pid) {
            live.version = Some((m.pid, process::exe_path(m.pid).map(|p| p.to_string_lossy().into_owned())));
        }
        live.version.as_ref().and_then(|v| v.1.clone())
    });
    let gpu = main.filter(|_| fast).and_then(|m| {
        let usage = s.metrics.gpu_fresh(if live.gpu_slow { GPU_SLOWER } else { GPU_FAST });
        live.gpu_slow = usage.collect > GPU_COLLECT_SLOW;
        let adapters = usage.adapters.as_ref()?;
        let (_, on) = adapters
            .iter()
            .filter_map(|(luid, a)| Some((a.by_pid.get(&m.pid).copied()?, (luid, a))))
            .max_by(|a, b| a.0.total_cmp(&b.0))?;
        let alts = seen.iter().filter_map(|c| Some((c.id.clone(), on.1.by_pid.get(&c.pid).copied()?))).collect();
        Some(GpuIn { main_pct: on.1.pct, alts })
    });
    let system = s.metrics.system().and_then(|u| u.cpu_pct);
    let block = main
        .filter(|_| presenting && tick.is_multiple_of(2))
        .and_then(|m| crate::instances::frames::block(m.pid, 1, 2));
    let power = Power::of(live.battery);
    let mut store_guard = lock(&s.tuner.store);
    let store = &mut *store_guard;
    store.load(s, threads);
    let hardware = mode != TunerMode::Off && std::mem::take(&mut store.new_hardware);
    let warm = main_account
        .zip(store.model.as_ref())
        .and_then(|(m, model)| model.usual(power, m, at_ms))
        .map(|u| (u.avg_ms, u.tail_ms));
    let input = Input {
        mode,
        aim: v.tuner.aim,
        at_ms,
        main_account,
        main: state,
        alts,
        block,
        cpu_pct: system,
        alt_loading: seen.iter().any(|c| Some(c.account_id) != main_account && c.loads && !c.held),
        battery: live.battery,
        fps_cap: main.and_then(|m| m.fps_in_force),
        version: version.flatten(),
        log_event: main.is_some_and(|m| at_ms - m.log_at < LOG_NEAR_MS),
        stale,
        gpu,
        threads,
        warm,
        ram_full,
    };
    let mut core = lock(&s.tuner.core);
    if hardware {
        core.at_ms = at_ms;
        let d = TunerDecision { relearn: Some(Relearn::Hardware), ..core.decision(DecisionKind::Learned) };
        core.info(d);
    }
    let step_of = |c: &TunerCore| (c.run.as_ref().map(|r| r.phase), c.ramp_mark());
    let (was_phase, was_cpu_only, was_step, was_ramping) =
        (core.phase, core.cpu_only, step_of(&core), core.ramp.is_some());
    let usual_before = core.usual;
    let decisions = core.step(&input, now);
    let low_ms = core.blocks.iter().rev().take(2).map(Judged::tail).reduce(f64::max);
    let choppy = live
        .choppy
        .step(core.held_all(now), gave_up(was_ramping, &decisions), now)
        .zip(low_ms)
        .zip(core.usual.or(usual_before));
    let levels = core.levels();
    let level_sum: u16 = levels.values().map(|l| u16::from(l.level)).sum();
    let freeze = core.freeze_until();
    let usual = core.usual_now();
    let checking = core.run.is_some();
    let measuring = checking || core.ramp.is_some();
    let ramp_quiet = core.ramp_quiet();
    let observing = !measuring
        && matches!(core.phase, TunerPhase::Steady | TunerPhase::Protecting | TunerPhase::Easing | TunerPhase::NotAlts);
    let mut changed =
        !decisions.is_empty() || was_phase != core.phase || was_cpu_only != core.cpu_only || was_step != step_of(&core);
    drop(core);
    lease_freeze(freeze);
    if live.power != Some(power) {
        live.steady.clear();
        live.power = Some(power);
    }
    let mut costs_moved = false;
    let pair = crate::instances::gpu::pair();
    if let Some(model) = store.model.as_mut() {
        for (d, limit) in decisions.iter().filter_map(|d| Some((d, d.ramp?.limit()?))) {
            if let Some(main_account) = main_account {
                model.keep_ramp(power, costs::SavedRamp { n: u32::from(d.n), limit, main_account, at: d.at_ms });
                (store.dirty, store.saved) = (true, None);
            }
        }
        if let (Some(m), Some((avg_ms, tail_ms))) = (main_account, usual)
            && model.usual(power, m, at_ms).is_none_or(|u| (u.avg_ms, u.tail_ms) != (avg_ms, tail_ms))
        {
            model.keep_usual(power, costs::SavedUsual { avg_ms, tail_ms, main_account: m, at: at_ms });
            store.dirty = true;
        }
        if observing {
            let n = input.alts.iter().filter(|a| a.exempt.is_none()).count() as u32;
            let minutes =
                live.observed.map_or(0.0, |t| now.saturating_duration_since(t).min(TICK_GAP).as_secs_f64() / 60.0);
            model.observe(power, n, minutes, decisions.iter().any(|d| d.kind == DecisionKind::Squeeze));
            store.dirty = true;
        }
        let steady = read_cpu
            && !input.alts.is_empty()
            && !checking
            && !seen.iter().any(|c| c.loads)
            && (ramp_quiet || !s.bulk.any_busy())
            && s.metrics.own().cpu_pct.is_some_and(|c| c < OWN_QUIET_PCT);
        let mut usage = None;
        for c in seen.iter().filter(|_| read_cpu).filter(|c| Some(c.account_id) != main_account) {
            let Some((_, r)) = readings.get(&c.id) else { continue };
            let eligible = input.alts.iter().any(|a| a.id == c.id && matches!(a.exempt, None | Some(Exempt::Bench)));
            let key = (steady && eligible).then(|| costs::lane(c.gpu, c.gpu_adapter.as_deref(), pair)).flatten().map(
                |lane| BucketKey {
                    fps: FpsBucket::of(c.fps_in_force.map(u32::from)),
                    lane,
                    window: Window::of(process::main_window(c.pid).is_some_and(|(_, iconic)| iconic), c.micro),
                },
            );
            let level = levels.get(&c.id).map_or(0, |l| l.level);
            if let Some(cores) = live.steady.feed(&c.id, c.t0, r.cpu, key, level, now)
                && let Some(key) = key
            {
                let usage = usage.get_or_insert_with(|| s.metrics.gpu_fresh(LOAD_GPU_AGE));
                model.add(
                    power,
                    &key,
                    Sample { cores, commit_mb: r.private as f64 / MB, gpu: gpu_of(usage, c.pid, pair), at: at_ms },
                );
                (store.dirty, costs_moved) = (true, true);
            }
        }
    }
    live.steady.keep(|id| seen.iter().any(|c| c.id == id));
    live.observed = observing.then_some(now);
    let next = BucketKey {
        fps: FpsBucket::of(Some(v.fps_cap)),
        lane: if pair.is_some() { v.gpu } else { Gpu::Auto },
        window: Window::of(v.minimize_on_launch, v.tiny_on_launch),
    };
    let at = RoomAt {
        model: store.model.as_ref(),
        power,
        readings: &readings,
        alts: &input.alts,
        main: main.map(|m| m.id.as_str()),
        main_account,
        threads,
        at_ms,
    };
    if seen.is_empty() {
        changed |= live.suggestion.take().is_some();
        if live.room_at.is_none_or(|t| now.saturating_duration_since(t) >= CPU_SLOW) {
            live.room_at = Some(now);
            let room = room_now(s, &at, &next);
            changed |= room != live.room;
            live.room = room;
        }
    } else if read_cpu && !measuring && readings.values().all(|r| r.0.is_some()) {
        let room = room_now(s, &at, &next);
        let suggestion = room.and_then(|room| suggest(s, v, &at, &seen, &next, room));
        changed |= room != live.room || suggestion != live.suggestion;
        if let Some(g) = suggestion.as_ref().filter(|g| live.suggested.as_ref() != Some(&g.id)) {
            live.suggested = Some(g.id.clone());
            let mut core = lock(&s.tuner.core);
            core.at_ms = at_ms;
            let d = TunerDecision { would: false, pick: Some(g.pick), ..core.decision(DecisionKind::Suggested) };
            core.info(d);
        }
        live.room = room;
        live.suggestion = suggestion;
    }
    if store.dirty && store.saved.is_none_or(|t| now.saturating_duration_since(t) >= SAVE_EVERY) {
        store.save(s, now);
    }
    let published = {
        let mut l = lock(&s.tuner.levels);
        let moved = **l != levels;
        if moved {
            *l = Arc::new(levels);
        }
        moved
    };
    let same_main = live.main.as_ref().map(|l| l.instance_id.as_str()) == main.map(|m| m.id.as_str());
    live.main = main.map(|m| MainLive {
        instance_id: m.id.clone(),
        pid: m.pid,
        cap: m.fps_in_force,
        source: m.fps_source,
        why: match state {
            MainState::Running(why) => why,
            _ => FrameWhy::Off,
        },
    });
    if !same_main {
        live.history.clear();
    }
    if let Some(m) = main {
        let b = presenting.then(|| crate::instances::frames::block(m.pid, 1, 1)).flatten().unwrap_or_default();
        live.history.push_back(FrameSecond {
            at: at_ms,
            frames: b.frames,
            avg_ms: b.avg_ms,
            p99_ms: b.tail_ms,
            max_ms: b.max_ms,
            cpu_pct: system,
            level_sum,
        });
        while live.history.len() > HISTORY {
            live.history.pop_front();
        }
    }
    drop(store_guard);
    drop(live_guard);
    let mut alerts: Vec<(Option<i64>, crate::discord::Event)> = decisions
        .iter()
        .filter_map(|d| {
            d.ramp
                .filter(|&end| d.kind == DecisionKind::RampDone && end != RampEnd::Stopped)
                .map(|end| (None, crate::discord::Event::TunerDone { n: d.n, end }))
        })
        .collect();
    if let Some(((cause, low_ms), u)) = choppy
        && let Some(name) = main_account.and_then(|m| crate::discord::named_in(s, m))
    {
        alerts.push((
            main_account,
            crate::discord::Event::MainChoppy {
                name,
                low: (1000.0 / low_ms).round() as u32,
                usual: (1000.0 / u.tail).round() as u32,
                cause,
            },
        ));
    }
    for d in &decisions {
        log::info!(
            "tuner: {:?}{} (instance {:?}, level {} -> {}, {} alts)",
            d.kind,
            if d.would { " (would)" } else { "" },
            d.instance_id,
            d.from,
            d.to,
            d.n
        );
        keep(&s.db, d);
    }
    Ticked { view: changed || published, costs: costs_moved, alerts }
}
