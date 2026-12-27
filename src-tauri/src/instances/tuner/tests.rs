use super::decisions::{Context, Relearn, Signal, activity_detail};
use super::find_limit::{RampTarget, RampWant, pick_for};
use super::lease::due;
use super::protect::{BUDGET, EFFECT_BLOCKS, EFFECT_GAP, HOLD_MAX, exempt_of, top_of};
use super::quick_check::{FREEZE_MAX, judge_run};
use super::sampling::{GpuIn, gave_up};
use super::status::{GpuLoad, gpu_rows};
use super::*;
use crate::instances::costs::{self, RoomLimit};
use crate::model::{Gpu, GpuAdapter, Limits, TunerAim};

const ALTS: [&str; 3] = ["a", "b", "c"];

fn block(frames: u32, avg_ms: f64, tail_ms: f64, hitches: u32) -> Block {
    Block { frames, avg_ms, tail_ms, max_ms: tail_ms + 2.0, hitches }
}

fn smooth() -> Block {
    block(120, 16.7, 20.0, 0)
}

fn bad() -> Block {
    block(90, 22.2, 40.0, 0)
}

struct Sim {
    core: TunerCore,
    t0: Instant,
    s: u64,
    inp: Input,
}

impl Sim {
    fn new(mode: TunerMode, alts: &[(&str, f64)]) -> Sim {
        let alts = alts
            .iter()
            .enumerate()
            .map(|(i, (id, pre))| AltIn {
                id: (*id).into(),
                account_id: i as i64 + 10,
                exempt: None,
                cpu_pct: Some(*pre),
                uncapped: false,
                ready: true,
            })
            .collect();
        let inp = Input {
            mode,
            aim: TunerAim::Balanced,
            at_ms: 0,
            main_account: Some(1),
            main: MainState::Running(FrameWhy::Ok),
            alts,
            block: None,
            cpu_pct: Some(50.0),
            alt_loading: false,
            battery: Some(false),
            fps_cap: None,
            version: Some("v1".into()),
            log_event: false,
            stale: false,
            gpu: None,
            threads: 16,
            warm: None,
            ram_full: false,
        };
        Sim { core: TunerCore::new(), t0: Instant::now(), s: 0, inp }
    }

    fn auto() -> Sim {
        Sim::new(TunerMode::Auto, &[("a", 10.0), ("b", 20.0), ("c", 5.0)])
    }

    fn now(&self) -> Instant {
        self.t0 + Duration::from_secs(self.s)
    }

    fn tick(&mut self, b: Option<Block>) -> Vec<TunerDecision> {
        self.s += 1;
        self.inp.at_ms = self.s as i64 * 1000;
        self.inp.block = b.filter(|_| self.s.is_multiple_of(2));
        let now = self.now();
        self.core.step(&self.inp, now)
    }

    fn run(&mut self, secs: u64, b: Block) -> Vec<TunerDecision> {
        (0..secs).flat_map(|_| self.tick(Some(b))).collect()
    }

    fn learned(&mut self) {
        let d = self.run(24, smooth());
        assert!(d.iter().any(|d| d.kind == DecisionKind::Learned), "learned in 20 s");
        assert_eq!(self.core.phase, TunerPhase::Steady);
    }

    fn levels(&self) -> Vec<u8> {
        ALTS.iter().map(|id| self.core.alts.get(*id).map_or(0, |a| a.level)).collect()
    }
}

fn kinds(d: &[TunerDecision]) -> Vec<DecisionKind> {
    d.iter().map(|d| d.kind).collect()
}

#[test]
fn levels_bind_relative_to_what_an_alt_uses() {
    assert_eq!((floor_of(16), floor_of(8), floor_of(64)), (3, 5, 2));
    assert_eq!((cap_at(10.0, 2, 3), cap_at(10.0, 3, 3)), (8, 5));
    assert_eq!(top_of(Some(10.0), 3, false), 3);
    assert_eq!(top_of(Some(3.3), 3, false), 1, "3 % is not under 90 % of 3.3 %: the cap would not bind");
    assert_eq!(top_of(Some(4.0), 3, false), 2, "L3 would be the same 3 % as L2");
    assert_eq!(top_of(Some(40.0), 3, true), 1, "a refused cap stays at eco");
    assert_eq!(top_of(None, 3, false), 1, "unmeasured: eco only");
}

#[test]
fn one_bad_block_or_one_hitch_does_nothing_and_two_of_three_squeeze_every_alt() {
    let mut sim = Sim::auto();
    sim.learned();
    let hitch = Block { max_ms: 120.0, hitches: 1, ..smooth() };
    assert!(sim.run(6, hitch).is_empty(), "a lone hitch moves neither the tail nor the hitch count");
    assert!(sim.run(2, bad()).is_empty());
    assert!(sim.run(2, smooth()).is_empty());
    assert!(sim.run(2, smooth()).is_empty(), "one bad block of three");
    assert_eq!(sim.levels(), [0, 0, 0]);
    sim.run(2, bad());
    let d = sim.run(2, smooth()).into_iter().chain(sim.run(2, bad())).collect::<Vec<_>>();
    assert_eq!(kinds(&d), [DecisionKind::Squeeze]);
    assert_eq!((d[0].n, d[0].to, d[0].cause.map(|c| c.signal)), (3, 2, Some(Signal::Avg)));
    assert_eq!(sim.levels(), [2, 2, 2]);
    assert_eq!(sim.core.phase, TunerPhase::Protecting);
    assert_eq!(sim.core.levels()["a"], Lv { level: 2, cap: Some(8) });
}

#[test]
fn what_an_alt_used_while_loading_never_sets_its_cap() {
    let mut sim = Sim::new(TunerMode::Auto, &[("a", 25.0), ("b", 10.0)]);
    sim.inp.alts[0].exempt = Some(Exempt::Loading);
    sim.learned();
    assert_eq!(sim.core.alts["a"].pre, Some(25.0));
    sim.inp.alts[0].exempt = None;
    sim.inp.alts[0].cpu_pct = Some(10.0);
    sim.run(2, smooth());
    let d = sim.run(4, bad());
    assert_eq!(kinds(&d), [DecisionKind::Squeeze]);
    assert_eq!(sim.core.levels()["a"], Lv { level: 2, cap: Some(8) }, "8 from 10 %, not 20 from 25 %");
}

#[test]
fn the_effect_check_holds_then_tightens_the_heavier_half_then_all() {
    let mut sim = Sim::auto();
    sim.learned();
    sim.run(4, bad());
    let at = sim.core.check.expect("armed").at;
    let better = block(110, 18.5, 34.0, 0);
    let d = sim.run(12, better);
    assert_eq!(kinds(&d), [DecisionKind::Tighten], "better by 15 % but still bad");
    let e = d[0].effect.unwrap();
    assert!(e.after_s >= 12 && (e.tail_before, e.tail_after) == (40.0, 34.0));
    let used: Vec<_> = sim.core.blocks.iter().filter(|j| j.start >= at + EFFECT_GAP).collect();
    assert!(
        used.len() >= EFFECT_BLOCKS && used.iter().all(|j| j.start >= at + EFFECT_GAP),
        "after starts 2 s past the change, 8 s or more"
    );
    assert_eq!(sim.levels(), [3, 3, 2], "the heavier half: b and a");
    let d = sim.run(14, block(115, 18.0, 30.5, 0));
    assert_eq!(kinds(&d), [DecisionKind::Tighten]);
    assert_eq!(sim.levels(), [3, 3, 3], "then all to the top");
    let d = sim.run(14, smooth());
    assert!(d.is_empty() && sim.core.check.is_none(), "smooth again: held");
    assert_eq!(sim.levels(), [3, 3, 3]);
}

#[test]
fn main_still_choppy_with_every_alt_at_its_top_is_what_the_alert_waits_for() {
    let mut sim = Sim::auto();
    sim.learned();
    assert!(!sim.core.held_all(sim.now()));
    sim.run(4, bad());
    assert!(!sim.core.held_all(sim.now()), "room left above L2");
    sim.run(12, block(110, 18.5, 34.0, 0));
    sim.run(14, block(115, 18.0, 30.5, 0));
    assert_eq!(sim.levels(), [3, 3, 3]);
    assert!(sim.core.held_all(sim.now()));
    sim.run(20, smooth());
    assert!(!sim.core.held_all(sim.now()), "calm again");
    let mut watch = Sim::new(TunerMode::Watch, &[("a", 10.0)]);
    watch.learned();
    watch.run(30, bad());
    assert!(!watch.core.held_all(watch.now()), "Watch holds nothing back");
}

#[test]
fn no_gain_is_not_alts_then_l1_eases_back_and_escalation_waits() {
    let mut sim = Sim::auto();
    sim.learned();
    sim.run(4, bad());
    let d = sim.run(14, bad());
    assert!(kinds(&d).contains(&DecisionKind::NotAlts) && kinds(&d).contains(&DecisionKind::Relearned));
    let n = d.iter().find(|d| d.kind == DecisionKind::NotAlts).unwrap();
    assert_eq!((n.context, n.n), (Some(Context::Game), 3));
    assert_eq!(sim.levels(), [1, 1, 1]);
    assert_eq!(sim.core.stack.len(), 3);
    assert_eq!(sim.core.phase, TunerPhase::NotAlts);
    assert!(sim.core.usual.is_none());
    let d = sim.run(90, smooth());
    assert_eq!(kinds(&d).iter().filter(|k| **k == DecisionKind::Ease).count(), 3);
    assert!(kinds(&d).contains(&DecisionKind::Released) && kinds(&d).contains(&DecisionKind::Learned), "relearned");
    assert_eq!(sim.levels(), [0, 0, 0]);
}

#[test]
fn a_dip_inside_the_lockout_does_not_escalate() {
    let mut sim = Sim::auto();
    sim.learned();
    sim.run(4, bad());
    sim.run(14, bad());
    assert!(sim.core.lockout.is_some());
    sim.core.usual = Some(Usual { avg: 16.7, tail: 20.0 });
    let d = sim.run(4, bad());
    assert!(!kinds(&d).contains(&DecisionKind::Squeeze), "locked out");
    assert_eq!(sim.levels(), [1, 1, 1]);
}

#[test]
fn a_dip_while_an_alt_loads_squeezes_without_a_check_or_lockout() {
    let mut sim = Sim::auto();
    sim.learned();
    sim.inp.alt_loading = true;
    let d = sim.run(4, bad());
    assert_eq!(kinds(&d), [DecisionKind::Squeeze]);
    assert_eq!(d[0].context, Some(Context::AltLoading));
    assert!(sim.core.check.is_none());
    let d = sim.run(30, bad());
    assert!(!kinds(&d).contains(&DecisionKind::NotAlts) && sim.core.lockout.is_none());
}

#[test]
fn an_alt_that_starts_loading_cancels_an_armed_check() {
    let mut sim = Sim::auto();
    sim.learned();
    sim.run(4, bad());
    assert!(sim.core.check.is_some());
    sim.inp.alt_loading = true;
    let d = sim.run(14, bad());
    assert!(!kinds(&d).contains(&DecisionKind::NotAlts) && sim.core.lockout.is_none() && sim.core.check.is_none());
}

#[test]
fn a_spike_near_a_log_event_is_ignored_but_a_stalled_or_slow_main_is_still_judged() {
    let mut sim = Sim::auto();
    sim.learned();
    sim.inp.log_event = true;
    assert!(sim.run(6, Block { max_ms: 300.0, ..bad() }).is_empty());
    for b in [block(1, 300.0, 300.0, 0), block(8, 250.0, 260.0, 0)] {
        let mut sim = Sim::auto();
        sim.learned();
        sim.inp.log_event = true;
        assert_eq!(kinds(&sim.run(4, b)), [DecisionKind::Squeeze]);
    }
}

#[test]
fn calm_for_16_s_then_eases_one_step_every_15_s_lightest_last_in_first_out() {
    let mut sim = Sim::auto();
    sim.learned();
    sim.run(4, bad());
    let bad_at = sim.s;
    let mut eases = Vec::new();
    for _ in 0..60 {
        for d in sim.tick(Some(smooth())) {
            if d.kind == DecisionKind::Ease {
                eases.push((sim.s - bad_at, d.instance_id.unwrap()));
            }
        }
    }
    assert_eq!(eases.iter().map(|e| e.1.as_str()).collect::<Vec<_>>(), ["c", "a", "b"]);
    assert_eq!(eases.iter().map(|e| e.0).collect::<Vec<_>>(), [16, 31, 46]);
    assert_eq!(sim.core.phase, TunerPhase::Steady);
}

#[test]
fn a_relapse_reverts_pins_and_doubles_the_hold_and_flapping_holds_10_min() {
    let mut sim = Sim::auto();
    sim.learned();
    sim.run(4, bad());
    sim.run(18, smooth());
    assert_eq!(sim.levels(), [2, 2, 0], "c eased");
    let d = sim.run(4, bad());
    assert_eq!(kinds(&d), [DecisionKind::Relapse]);
    assert_eq!(sim.levels(), [2, 2, 2]);
    assert_eq!(sim.core.hold, Duration::from_secs(30));
    assert!(sim.core.alts["c"].pinned.is_some());

    let mut sim = Sim::new(TunerMode::Auto, &[("a", 10.0)]);
    sim.learned();
    let mut flaps = 0;
    for _ in 0..3 {
        sim.run(4, bad());
        let d = sim.run(40, smooth());
        assert!(kinds(&d).contains(&DecisionKind::Released));
        flaps += kinds(&d).iter().filter(|k| **k == DecisionKind::Flapping).count();
    }
    assert_eq!((flaps, sim.core.hold), (1, HOLD_MAX));
}

#[test]
fn a_slow_but_presenting_main_is_judged_on_rate_and_a_collapse_is_severe() {
    let mut sim = Sim::auto();
    sim.learned();
    let slow = block(8, 250.0, 260.0, 0);
    let d = sim.run(4, slow);
    assert_eq!(kinds(&d), [DecisionKind::Squeeze]);
    assert_eq!(d[0].cause.map(|c| c.signal), Some(Signal::Rate));
    assert_eq!(sim.levels(), [3, 3, 3], "severe: one level past L2");
    assert_ne!(sim.core.phase, TunerPhase::MainLoading);

    let mut sim = Sim::auto();
    sim.learned();
    sim.run(4, block(1, 0.0, 0.0, 0));
    assert_eq!(sim.levels(), [3, 3, 3], "two stalled blocks");
}

#[test]
fn main_loading_minimized_or_hung_freezes_levels_and_learning() {
    for why in [FrameWhy::Loading, FrameWhy::Minimized, FrameWhy::Hung] {
        let mut sim = Sim::auto();
        sim.learned();
        sim.run(4, bad());
        let levels = sim.levels();
        sim.inp.main = MainState::Running(why);
        let d = sim.run(60, bad());
        assert!(d.is_empty(), "{why:?}");
        assert_eq!(sim.levels(), levels);
        assert!(sim.core.cpu_only.is_none(), "{why:?} is not a reason for CPU-only");
        assert_eq!(sim.core.phase == TunerPhase::MainLoading, why == FrameWhy::Loading);
    }
    let mut sim = Sim::auto();
    sim.learned();
    sim.run(4, bad());
    sim.s += 5;
    assert!(sim.tick(Some(bad())).is_empty(), "a tick gap over 3 s freezes");
}

#[test]
fn cpu_only_after_10_s_without_frames_and_back_after_3_blocks() {
    let mut sim = Sim::auto();
    sim.learned();
    sim.inp.main = MainState::Running(FrameWhy::NoAccess);
    let d = sim.run(9, smooth());
    assert!(d.is_empty());
    let d = sim.run(1, smooth());
    assert_eq!(kinds(&d), [DecisionKind::CpuOnly]);
    assert_eq!(sim.core.cpu_only, Some(FrameWhy::NoAccess));
    sim.inp.cpu_pct = Some(95.0);
    let d = sim.run(6, smooth());
    assert_eq!(kinds(&d), [DecisionKind::Squeeze]);
    assert_eq!(sim.levels(), [2, 2, 2], "no L3 and no check on CPU alone");
    assert!(sim.core.check.is_none());
    sim.inp.cpu_pct = Some(60.0);
    let d = sim.run(16, smooth());
    assert_eq!(kinds(&d), [DecisionKind::Ease], "calm after 15 s under 75 %");
    sim.inp.main = MainState::Running(FrameWhy::Ok);
    let d = sim.run(4, smooth());
    assert!(!kinds(&d).contains(&DecisionKind::FramesBack));
    let d = sim.run(2, smooth());
    assert!(kinds(&d).contains(&DecisionKind::FramesBack));
    assert!(sim.core.cpu_only.is_none());
}

#[test]
fn relearns_on_a_lasting_shift_a_power_change_and_learns_at_a_constant_level() {
    let mut sim = Sim::auto();
    sim.learned();
    sim.inp.alt_loading = true;
    let faster = block(160, 12.5, 15.0, 0);
    let d = sim.run(70, faster);
    assert!(d.iter().any(|d| d.relearn == Some(Relearn::Shift)), "25 % faster for 60 s");

    let mut sim = Sim::auto();
    sim.learned();
    sim.inp.battery = Some(true);
    let d = sim.run(1, smooth());
    assert_eq!(d.iter().map(|d| d.relearn).collect::<Vec<_>>(), [Some(Relearn::Power)]);
    assert!(sim.core.usual.is_none());

    let mut sim = Sim::auto();
    sim.run(2, smooth());
    for a in sim.core.alts.values_mut() {
        a.level = 1;
    }
    sim.core.levels_at = Some(sim.now());
    let d = sim.run(34, smooth());
    assert!(kinds(&d).contains(&DecisionKind::Learned), "usual for the current hold-back");
    assert_eq!(sim.levels(), [1, 1, 1]);
}

#[test]
fn twenty_alts_squeezed_and_severe_spend_one_decision_each() {
    let ids: Vec<String> = (0..20).map(|i| format!("alt{i:02}")).collect();
    let alts: Vec<(&str, f64)> = ids.iter().map(|id| (id.as_str(), 12.0)).collect();
    let mut sim = Sim::new(TunerMode::Auto, &alts);
    sim.learned();
    let d = sim.run(4, block(1, 0.0, 0.0, 0));
    assert_eq!(kinds(&d), [DecisionKind::Squeeze]);
    assert_eq!(d[0].n, 20);
    assert!(sim.core.rate_frozen.is_none() && sim.core.budget.len() == 1);
    for _ in 0..BUDGET {
        let d = sim.core.decision(DecisionKind::Ease);
        sim.core.acted = false;
        sim.core.act_on(d, sim.now());
    }
    assert!(sim.core.rate_frozen.is_some(), "13 in a minute");
    assert_eq!(sim.core.decisions.back().map(|d| d.kind), Some(DecisionKind::RateLimited));
}

#[test]
fn watch_keeps_virtual_levels_publishes_none_and_lets_go_when_calm() {
    let mut sim = Sim::new(TunerMode::Watch, &[("a", 10.0), ("b", 20.0), ("c", 5.0)]);
    sim.learned();
    let d = sim.run(4, block(110, 18.0, 20.0, 4));
    assert_eq!(kinds(&d), [DecisionKind::Squeeze]);
    assert!(d[0].would);
    assert_eq!(sim.levels(), [3, 3, 3], "severe: +1 for everyone");
    assert!(sim.core.levels().is_empty() && sim.core.check.is_none());
    let d = sim.run(20, smooth());
    assert_eq!(kinds(&d), [DecisionKind::Released]);
    assert_eq!(sim.levels(), [0, 0, 0]);
}

#[test]
fn leaving_auto_or_losing_main_clears_every_level() {
    for change in 0..3 {
        let mut sim = Sim::auto();
        sim.learned();
        sim.run(4, bad());
        match change {
            0 => sim.inp.mode = TunerMode::Watch,
            1 => sim.inp.main = MainState::NotRunning,
            _ => sim.inp.main = MainState::Held,
        }
        let d = sim.run(1, smooth());
        assert_eq!(sim.levels(), [0, 0, 0]);
        assert!(sim.core.levels().is_empty());
        assert_eq!(change == 2, kinds(&d) == [DecisionKind::Paused]);
    }
    let mut sim = Sim::auto();
    sim.learned();
    sim.run(4, bad());
    for a in &mut sim.inp.alts {
        a.exempt = Some(Exempt::Foreground);
    }
    sim.run(1, smooth());
    assert_eq!(sim.levels(), [0, 0, 0], "no eligible alt left");
}

#[test]
fn each_exemption_leaves_an_alt_alone() {
    let none = Limits::default();
    assert_eq!(exempt_of(false, false, false, false, false, &none), None);
    assert_eq!(exempt_of(true, false, false, false, false, &none), Some(Exempt::Held));
    assert_eq!(exempt_of(false, false, false, false, true, &none), Some(Exempt::Foreground));
    assert_eq!(exempt_of(false, true, false, false, false, &none), Some(Exempt::FullQuality));
    assert_eq!(exempt_of(false, false, true, false, false, &none), Some(Exempt::Loading));
    assert_eq!(exempt_of(false, false, false, true, false, &none), Some(Exempt::Hung));
    assert_eq!(
        exempt_of(false, false, false, false, false, &Limits { cpu_cap: Some(50), ..none }),
        Some(Exempt::Manual)
    );
    assert_eq!(
        exempt_of(false, false, false, false, false, &Limits { affinity: Some(1), ..none }),
        Some(Exempt::Manual)
    );

    let mut sim = Sim::auto();
    sim.inp.alts[0].exempt = Some(Exempt::Manual);
    sim.learned();
    sim.run(4, bad());
    assert_eq!(sim.levels(), [0, 2, 2]);
    assert!(!sim.core.levels().contains_key("a"));
}

#[test]
fn reading_the_levels_never_moves_the_tuner() {
    let t = Tuner::new();
    let before = t.levels();
    for _ in 0..3 {
        assert!(Arc::ptr_eq(&before, &t.levels()));
    }
    assert!(!t.pace_hint());
    assert!(lock(&t.core).decisions.is_empty() && lock(&t.core).last_step.is_none());
}

#[test]
fn forgetting_drops_the_usual_and_every_level_and_says_so() {
    let mut sim = Sim::auto();
    sim.learned();
    sim.run(4, bad());
    assert_eq!(sim.levels(), [2, 2, 2]);
    let t = Tuner::new();
    *lock(&t.core) = sim.core;
    t.forget_usual(99_000);
    let core = lock(&t.core);
    assert!(core.usual.is_none() && core.learn.is_empty() && core.stack.is_empty());
    assert!(core.alts.values().all(|a| a.level == 0));
    let last = core.decisions.back().expect("logged");
    assert_eq!((last.kind, last.relearn, last.at_ms), (DecisionKind::Relearned, Some(Relearn::Asked), 99_000));
    assert!(core.fresh.is_empty(), "nothing for the tick to persist");
}

#[test]
fn graphics_card_rows_follow_the_pair_or_the_only_card() {
    let used = |pct: f64| super::super::gpu::AdapterUse { pct, by_pid: HashMap::new() };
    let adapters = HashMap::from([(1, used(12.0)), (2, used(70.0))]);
    let pair = [
        GpuAdapter { name: "Radeon 680M".into(), kind: Gpu::PowerSaving, luid: 1 },
        GpuAdapter { name: "RTX 4060".into(), kind: Gpu::HighPerformance, luid: 3 },
    ];
    assert_eq!(
        gpu_rows(&adapters, Some(&pair), Some("ignored")),
        [
            GpuLoad { name: "Radeon 680M".into(), kind: Some(Gpu::PowerSaving), pct: 12.0 },
            GpuLoad { name: "RTX 4060".into(), kind: Some(Gpu::HighPerformance), pct: 0.0 },
        ]
    );
    assert_eq!(
        gpu_rows(&adapters, None, Some("RTX 4060")),
        [GpuLoad { name: "RTX 4060".into(), kind: None, pct: 70.0 }]
    );
    assert!(gpu_rows(&adapters, None, None).is_empty());
}

fn tail(t: f64) -> Block {
    block(120, 16.7, t, 0)
}

impl Sim {
    fn check(&mut self, a: f64, b: f64) -> Vec<TunerDecision> {
        self.check_with(|phase| if phase % 2 == 1 { b } else { a })
    }

    fn check_with(&mut self, tail_in: impl Fn(usize) -> f64) -> Vec<TunerDecision> {
        self.core.asked = true;
        let mut out = Vec::new();
        for _ in 0..60 {
            let phase = self.core.run.as_ref().map_or(0, |r| r.phase);
            out.extend(self.tick(Some(tail(tail_in(phase)))));
            if self.core.run.is_none() && !self.core.asked {
                break;
            }
        }
        out
    }
}

fn checked(d: &[TunerDecision]) -> &TunerDecision {
    d.iter().find(|d| d.kind == DecisionKind::Checked).expect("a checked decision")
}

#[test]
fn a_quick_check_runs_a_b_a_b_a_with_four_blocks_a_phase_and_freezes_only_in_b() {
    let mut sim = Sim::auto();
    sim.learned();
    sim.core.asked = true;
    let start = sim.s;
    let mut seen = Vec::new();
    while sim.core.asked || sim.core.run.is_some() {
        let phase = sim.core.run.as_ref().map(|r| r.phase);
        sim.tick(Some(tail(if phase.is_some_and(|p| p % 2 == 1) { 30.0 } else { 40.0 })));
        let Some(run) = sim.core.run.as_ref() else { break };
        assert_eq!(sim.core.phase, TunerPhase::Checking);
        if run.freezing() {
            assert_eq!(
                sim.core.levels(),
                ["a", "b", "c"]
                    .map(|id| (id.to_owned(), Lv { level: 1, cap: Some(3) }))
                    .into_iter()
                    .collect::<Levels>()
            );
            assert_eq!(sim.core.freeze_until(), Some(run.at + FREEZE_MAX));
        } else {
            assert!(sim.core.levels().is_empty() && sim.core.freeze_until().is_none());
        }
        seen.push((run.phase, run.tails.iter().map(Vec::len).collect::<Vec<_>>()));
    }
    assert_eq!(seen.last().unwrap().1, [4, 4, 4, 4, 4], "the first block after each change is dropped");
    assert!((50..=52).contains(&(sim.s - start)), "about 50 s");
    let d = sim.core.decisions.back().unwrap();
    let check = d.check.as_ref().unwrap();
    assert_eq!((d.kind, d.would, d.n, check.verdict), (DecisionKind::Checked, false, 3, CheckVerdict::Costs));
    assert_eq!(check.cost_pct, Some(25.0));
    assert_eq!(d.effect.map(|e| (e.tail_before, e.tail_after)), Some((40.0, 30.0)));
    assert!(DecisionKind::Checked.kept());
    assert!(sim.core.levels().is_empty() && sim.core.phase != TunerPhase::Checking);
}

#[test]
fn a_quick_check_says_no_cost_too_busy_or_too_noisy() {
    let ran = |a: [f64; 3], b: [f64; 2]| {
        let tails = [vec![a[0]; 4], vec![b[0]; 4], vec![a[1]; 4], vec![b[1]; 4], vec![a[2]; 4]];
        judge_run(&tails)
    };
    assert_eq!(ran([40.0; 3], [39.0; 2]).verdict, CheckVerdict::NoCost);
    let busy = ran([40.0, 46.0, 40.0], [30.0; 2]);
    assert_eq!(
        (busy.verdict, busy.spread.map(|s| (s * 1000.0).round())),
        (CheckVerdict::TooBusy, Some(143.0)),
        "an A spread over 8 %"
    );
    assert_eq!(ran([40.0, 42.0, 41.0], [30.0; 2]).verdict, CheckVerdict::Costs, "a spread under 8 % is fine");
    assert_eq!(ran([40.0; 3], [30.0, 42.0]).verdict, CheckVerdict::Noisy, "the B phases disagree");
    assert_eq!(ran([40.0; 3], [38.0, 36.0]).verdict, CheckVerdict::Noisy, "below A but under 10 %");
    assert_eq!(ran([40.0; 3], [45.0; 2]).verdict, CheckVerdict::Noisy, "worse while frozen");
    let mut few = [vec![40.0; 4], vec![30.0; 2], vec![40.0; 4], vec![30.0; 4], vec![40.0; 4]];
    assert_eq!(judge_run(&few).verdict, CheckVerdict::Noisy, "too few blocks in a phase");
    few[1].push(30.0);
    assert_eq!(judge_run(&few).verdict, CheckVerdict::Costs);

    let mut sim = Sim::auto();
    sim.learned();
    let d = sim.check(40.0, 39.0);
    assert_eq!(checked(&d).check.as_ref().map(|c| c.verdict), Some(CheckVerdict::NoCost));
    let d = sim.check_with(|p| [40.0, 30.0, 40.0, 42.0, 40.0][p]);
    assert_eq!(checked(&d).check.as_ref().map(|c| c.verdict), Some(CheckVerdict::Noisy));
}

#[test]
fn a_quick_check_with_mostly_unfreezable_alts_is_invalid_and_lists_them() {
    let mut sim = Sim::new(TunerMode::Watch, &[("a", 3.0), ("b", 30.0), ("c", 40.0)]);
    sim.inp.alts[2].exempt = Some(Exempt::Foreground);
    sim.learned();
    let d = sim.check(40.0, 30.0);
    let check = checked(&d).check.clone().unwrap();
    assert_eq!(check.verdict, CheckVerdict::FewFreezable, "30 of 73 % can be held back");
    assert_eq!(check.unfrozen, [10, 12], "a is already light, c is in front");
    assert!(sim.core.run.is_none() && sim.core.levels().is_empty());

    let mut sim = Sim::new(TunerMode::Watch, &[("a", 3.0), ("b", 30.0)]);
    sim.learned();
    let d = sim.check(40.0, 30.0);
    let c = checked(&d);
    assert_eq!(
        (c.check.as_ref().unwrap().verdict, c.check.as_ref().unwrap().unfrozen.clone(), c.would),
        (CheckVerdict::Costs, vec![10], false),
        "Watch measures too"
    );
}

#[test]
fn a_quick_check_stops_on_a_fleet_change_an_automatic_launch_stop_a_busy_main_or_a_long_freeze() {
    type Change = fn(&mut Sim);
    let cases: [(&str, Change, CheckVerdict); 6] = [
        ("fleet", |sim| drop(sim.inp.alts.pop()), CheckVerdict::Fleet),
        ("front", |sim| sim.inp.alts[0].exempt = Some(Exempt::Foreground), CheckVerdict::Fleet),
        ("main", |sim| sim.inp.main = MainState::Running(FrameWhy::Minimized), CheckVerdict::MainBusy),
        ("mode", |sim| sim.inp.mode = TunerMode::Watch, CheckVerdict::Stopped),
        ("gap", |sim| sim.s += 4, CheckVerdict::Stalled),
        ("freeze", |sim| sim.s += 2, CheckVerdict::Stalled),
    ];
    for (name, change, want) in cases {
        let mut sim = Sim::auto();
        sim.learned();
        sim.core.asked = true;
        while sim
            .core
            .run
            .as_ref()
            .is_none_or(|r| r.phase < 1 || sim.now().saturating_duration_since(r.at) < Duration::from_secs(9))
        {
            sim.tick(Some(tail(40.0)));
        }
        change(&mut sim);
        let d = sim.tick(Some(tail(40.0)));
        assert_eq!(checked(&d).check.as_ref().map(|c| c.verdict), Some(want), "{name}");
        assert!(sim.core.run.is_none(), "{name}");
        assert!(sim.core.levels().is_empty(), "{name}: the Freeze is over");
    }
    for (why, act) in
        [(CheckVerdict::AutoLaunch, Tuner::outside_launch as fn(&Tuner)), (CheckVerdict::Stopped, Tuner::stop)]
    {
        let mut sim = Sim::auto();
        sim.learned();
        sim.core.asked = true;
        sim.run(12, tail(40.0));
        let t = Tuner::new();
        *lock(&t.core) = std::mem::take(&mut sim.core);
        assert!(t.running());
        act(&t);
        sim.core = std::mem::take(&mut *lock(&t.core));
        let d = sim.run(1, tail(40.0));
        assert_eq!(checked(&d).check.as_ref().map(|c| c.verdict), Some(why));
    }
    let t = Tuner::new();
    t.outside_launch();
    assert!(lock(&t.core).outside.is_none(), "nothing to spoil without a run");
}

#[test]
fn a_quick_check_asked_without_main_frames_ends_at_once_and_the_controller_waits_for_it() {
    let mut sim = Sim::auto();
    sim.learned();
    sim.inp.main = MainState::Running(FrameWhy::Loading);
    sim.core.asked = true;
    let d = sim.run(1, tail(40.0));
    assert_eq!(checked(&d).check.as_ref().map(|c| c.verdict), Some(CheckVerdict::MainBusy));
    assert!(!sim.core.asked && sim.core.run.is_none());

    let mut sim = Sim::auto();
    sim.learned();
    sim.core.asked = true;
    let d = sim.run(20, bad());
    assert!(!kinds(&d).contains(&DecisionKind::Squeeze), "no squeeze mid-check");
    assert_eq!(sim.levels(), [0, 0, 0]);
    let pre = sim.core.alts["a"].pre;
    sim.inp.alts[0].cpu_pct = Some(1.0);
    sim.run(10, tail(20.0));
    assert_eq!(sim.core.alts["a"].pre, pre, "no cost samples while frozen");

    let t = Tuner::new();
    assert!(t.ask_check().is_err(), "off");
    let mut sim = Sim::auto();
    sim.learned();
    *lock(&t.core) = std::mem::take(&mut sim.core);
    assert!(t.ask_check().is_ok() && t.running());
    assert!(t.ask_check().is_err(), "one at a time");
}

#[test]
fn a_warm_start_takes_the_saved_usual_once_and_again_only_after_a_power_change() {
    let mut sim = Sim::auto();
    sim.inp.warm = Some((16.7, 20.0));
    sim.run(2, smooth());
    assert_eq!(
        (sim.core.usual, sim.core.phase),
        (Some(Usual { avg: 16.7, tail: 20.0 }), TunerPhase::Steady),
        "no 20 s of learning"
    );
    sim.core.relearn(Relearn::Shift);
    sim.run(2, smooth());
    assert!(sim.core.usual.is_none(), "a shift means the saved usual is stale");
    sim.inp.battery = Some(true);
    sim.inp.warm = Some((25.0, 30.0));
    sim.run(1, smooth());
    assert_eq!(sim.core.usual, Some(Usual { avg: 25.0, tail: 30.0 }), "the battery's own usual");
}

#[test]
fn the_lease_fires_on_a_stale_tick_or_a_passed_freeze_deadline() {
    let t = Instant::now();
    let at = |s: u64| t + Duration::from_secs(s);
    assert!(!due(at(30), Some(at(0)), None, false), "nothing leased");
    assert!(!due(at(20), Some(at(0)), None, true));
    assert!(due(at(21), Some(at(0)), None, true));
    assert!(!due(at(5), Some(at(4)), Some(at(12)), true));
    assert!(due(at(12), Some(at(11)), Some(at(12)), true), "a Freeze ends at 12 s even with the tick alive");
    assert!(!due(at(100), None, None, true), "no tick yet");
}

impl Sim {
    fn start_ramp(&mut self, accounts: usize, alternate: bool) {
        let plan = RampPlan {
            account_ids: (0..accounts as i64).map(|k| 100 + k).collect(),
            target: RampTarget::Server,
            alternate,
            close_last: true,
        };
        self.core.start_ramp(&plan, true);
    }

    fn launch(&mut self, pre: f64) -> Option<(i64, Option<TunerPick>)> {
        let RampWant::Launch(account, pick) = self.core.want_ramp() else { return None };
        let id = format!("r{account}");
        self.inp.alts.push(AltIn {
            id: id.clone(),
            account_id: account,
            exempt: None,
            cpu_pct: Some(pre),
            uncapped: false,
            ready: true,
        });
        self.core.launched(Ok((id, pick.unwrap_or_default())), self.now());
        Some((account, pick))
    }

    fn until_done(&mut self, secs: u64, b: Block) -> Vec<TunerDecision> {
        let mut out = Vec::new();
        for _ in 0..secs {
            out.extend(self.tick(Some(b)));
            if self.core.ramp.is_none() {
                break;
            }
        }
        out
    }
}

fn ramp_end(d: &[TunerDecision]) -> Option<(RampEnd, u8)> {
    d.iter().find(|d| d.kind == DecisionKind::RampDone).map(|d| (d.ramp.expect("an end"), d.n))
}

#[test]
fn a_ramp_launches_one_alt_at_a_time_settles_measures_and_ends_when_all_fit() {
    let mut sim = Sim::auto();
    sim.learned();
    sim.start_ramp(2, false);
    assert!(matches!(sim.core.want_ramp(), RampWant::Launch(100, None)));
    assert!(matches!(sim.core.want_ramp(), RampWant::Wait), "one launch at a time");
    sim.core.launched(Ok(("r100".into(), TunerPick::default())), sim.now());
    sim.inp.alts.push(AltIn {
        id: "r100".into(),
        account_id: 100,
        exempt: Some(Exempt::Loading),
        cpu_pct: Some(10.0),
        uncapped: false,
        ready: false,
    });
    assert!(sim.run(30, smooth()).iter().all(|d| d.kind != DecisionKind::RampStep), "no settle while it loads");
    assert_eq!(sim.core.phase, TunerPhase::Ramping);
    let alt = sim.inp.alts.last_mut().unwrap();
    (alt.exempt, alt.ready) = (None, true);
    let d = sim.run(49, smooth());
    assert!(!kinds(&d).contains(&DecisionKind::RampStep), "20 s settle and 30 s measure");
    let d = sim.run(2, smooth());
    let step = d.iter().find(|d| d.kind == DecisionKind::RampStep).expect("the step passed");
    assert_eq!((step.account_id, step.n, step.would), (Some(100), 4, false));
    assert!(sim.launch(10.0).is_some_and(|(a, _)| a == 101));
    let d = sim.until_done(60, smooth());
    assert_eq!(ramp_end(&d), Some((RampEnd::AllFit, 5)));
    assert!(matches!(sim.core.want_ramp(), RampWant::Done), "nothing to close");
    assert!(DecisionKind::RampDone.kept() && !DecisionKind::RampStep.kept());
    assert_ne!(sim.core.phase, TunerPhase::Ramping);
}

#[test]
fn holding_alts_back_in_vain_during_find_my_limit_sends_no_choppy_alert() {
    let mut sim = Sim::new(TunerMode::Watch, &[("a", 10.0), ("b", 20.0), ("c", 5.0)]);
    sim.learned();
    sim.start_ramp(2, false);
    sim.launch(10.0);
    let mut gate = crate::discord::ChoppyGate::default();
    let mut held_back = false;
    for _ in 0..40 {
        let was_ramping = sim.core.ramp.is_some();
        let d = sim.tick(Some(bad()));
        held_back |= was_ramping && d.iter().any(|d| d.kind == DecisionKind::NotAlts && !d.would);
        assert_eq!(gate.step(sim.core.held_all(sim.now()), gave_up(was_ramping, &d), sim.now()), None);
    }
    assert!(held_back, "the ramp ran into NotAlts");
    let not_alts = TunerDecision { would: false, ..sim.core.decision(DecisionKind::NotAlts) };
    assert!(gave_up(false, &[not_alts]));
}

#[test]
fn a_finished_ramp_and_a_used_pick_reach_activity_and_a_suggestion_stays_in_memory() {
    let core = TunerCore::new();
    let ramp = TunerDecision { n: 5, ramp: Some(RampEnd::Smooth), ..core.decision(DecisionKind::RampDone) };
    assert_eq!(activity_detail(&ramp).as_deref(), Some("ramp:smooth:5"));
    let pick = TunerPick { fps_cap: Some(20), gpu: Some(Gpu::PowerSaving) };
    let applied = TunerDecision { pick: Some(pick), ..core.decision(DecisionKind::Applied) };
    assert_eq!(activity_detail(&applied).as_deref(), Some("pick:20:powerSaving"));
    let lane_only =
        TunerDecision { pick: Some(TunerPick { fps_cap: None, gpu: Some(Gpu::HighPerformance) }), ..applied.clone() };
    assert_eq!(activity_detail(&lane_only).as_deref(), Some("pick::highPerformance"));
    assert!(DecisionKind::Applied.kept() && !DecisionKind::Suggested.kept());
    assert_eq!(activity_detail(&TunerDecision { pick: Some(pick), ..core.decision(DecisionKind::Suggested) }), None);
    assert_eq!(activity_detail(&core.decision(DecisionKind::Checked)), None);
}

#[test]
fn every_stop_rule_names_its_limit_and_only_going_over_closes_the_last_alt() {
    type Setup = fn(&mut Sim);
    let light = |sim: &mut Sim| {
        for a in &mut sim.inp.alts {
            a.cpu_pct = Some(3.0);
        }
    };
    let cases: [(&str, Setup, Block, RampEnd, u64); 4] = [
        ("smooth", light, bad(), RampEnd::Smooth, 40),
        ("cpu", |sim| sim.inp.cpu_pct = Some(95.0), bad(), RampEnd::Cpu, 30),
        ("gpu", |sim| sim.inp.gpu = Some(GpuIn { main_pct: 96.0, alts: HashMap::new() }), smooth(), RampEnd::Gpu, 30),
        ("ram", |sim| sim.inp.ram_full = true, smooth(), RampEnd::Ram, 3),
    ];
    for (name, setup, b, want, within) in cases {
        let mut sim = Sim::new(TunerMode::Auto, &[("a", 3.0), ("b", 3.0), ("c", 3.0)]);
        sim.learned();
        sim.start_ramp(3, false);
        sim.launch(3.0);
        setup(&mut sim);
        let d = sim.until_done(within, b);
        assert_eq!(ramp_end(&d).map(|e| e.0), Some(want), "{name}");
        assert_eq!(ramp_end(&d).map(|e| e.1), Some(3), "{name}: the three alts that ran before");
        match want {
            RampEnd::Ram => {
                assert!(matches!(sim.core.want_ramp(), RampWant::Done), "{name}: memory ran out, the alt stays")
            }
            _ => assert!(
                matches!(sim.core.want_ramp(), RampWant::Close(id) if id == "r100"),
                "{name}: the last alt is closed"
            ),
        }
        assert!(want.limit().is_some(), "{name}");
    }
    let mut sim = Sim::auto();
    sim.learned();
    sim.start_ramp(1, false);
    sim.launch(10.0);
    sim.inp.alts.last_mut().unwrap().ready = false;
    let d = sim.until_done(200, smooth());
    assert_eq!(ramp_end(&d).map(|e| e.0), Some(RampEnd::NoJoin), "never reached the game");
    let mut sim = Sim::auto();
    sim.learned();
    sim.start_ramp(1, false);
    assert!(matches!(sim.core.want_ramp(), RampWant::Launch(..)));
    sim.core.launched(Err(RampEnd::Refused), sim.now());
    assert_eq!(ramp_end(&sim.run(1, smooth())).map(|e| e.0), Some(RampEnd::Refused));
}

#[test]
fn launch_knobs_alternate_in_order_only_when_allowed() {
    let order: Vec<(Option<u16>, Option<Gpu>)> =
        (0..6).map(|k| pick_for(k, true)).map(|p| (p.fps_cap, p.gpu)).collect();
    let (ps, hp) = (Some(Gpu::PowerSaving), Some(Gpu::HighPerformance));
    assert_eq!(order, [(Some(60), ps), (Some(30), hp), (Some(20), ps), (Some(15), hp), (Some(10), ps), (Some(60), hp)]);
    assert!((0..5).all(|k| pick_for(k, false).gpu.is_none()), "one graphics card or a bootstrapper: caps only");
    let mut sim = Sim::auto();
    sim.learned();
    sim.start_ramp(2, true);
    assert_eq!(sim.launch(10.0), Some((100, Some(TunerPick { fps_cap: Some(60), gpu: ps }))));
    let mut sim = Sim::auto();
    sim.learned();
    sim.start_ramp(2, false);
    assert_eq!(sim.launch(10.0), Some((100, None)), "nothing alternates without consent");
}

#[test]
fn an_outside_fleet_change_or_launch_aborts_the_ramp_but_its_own_launch_does_not() {
    type Change = fn(&mut Sim);
    let cases: [(&str, Change, RampEnd); 7] = [
        (
            "started",
            |sim| {
                sim.inp.alts.push(AltIn {
                    id: "x".into(),
                    account_id: 99,
                    exempt: None,
                    cpu_pct: None,
                    uncapped: false,
                    ready: false,
                })
            },
            RampEnd::Fleet,
        ),
        ("closed", |sim| drop(sim.inp.alts.remove(0)), RampEnd::Fleet),
        ("ours", |sim| drop(sim.inp.alts.pop()), RampEnd::NoJoin),
        ("rejoin", |sim| sim.core.outside = Some(CheckVerdict::AutoLaunch), RampEnd::AutoLaunch),
        ("stop", |sim| sim.core.outside = Some(CheckVerdict::Stopped), RampEnd::Stopped),
        ("main", |sim| sim.inp.main = MainState::Running(FrameWhy::Minimized), RampEnd::MainBusy),
        ("forgot", |sim| sim.core.usual = None, RampEnd::MainBusy),
    ];
    for (name, change, want) in cases {
        let mut sim = Sim::auto();
        sim.learned();
        sim.start_ramp(2, false);
        sim.launch(10.0);
        sim.run(4, smooth());
        change(&mut sim);
        let d = sim.run(1, smooth());
        assert_eq!(ramp_end(&d).map(|e| e.0), Some(want), "{name}");
        assert!(matches!(sim.core.want_ramp(), RampWant::Done), "{name}: only going over closes an alt");
    }
    let mut sim = Sim::auto();
    sim.learned();
    sim.start_ramp(2, false);
    assert!(matches!(sim.core.want_ramp(), RampWant::Launch(..)));
    sim.inp.alts.push(AltIn {
        id: "r100".into(),
        account_id: 100,
        exempt: Some(Exempt::Loading),
        cpu_pct: None,
        uncapped: false,
        ready: false,
    });
    assert!(sim.run(2, smooth()).is_empty(), "its own launch shows up before the runner hears back");
    sim.core.launched(Ok(("r100".into(), TunerPick::default())), sim.now());
    assert!(ramp_end(&sim.run(4, smooth())).is_none());
}

#[test]
fn stop_keeps_the_best_so_far_levels_and_watch_runs_the_ramp_on_auto() {
    let mut sim = Sim::new(TunerMode::Watch, &[("a", 10.0), ("b", 20.0), ("c", 5.0)]);
    sim.learned();
    sim.start_ramp(2, false);
    sim.launch(10.0);
    sim.run(4, bad());
    assert_eq!(sim.levels(), [2, 2, 2], "Auto while it runs");
    assert!(
        !sim.core.levels().is_empty() && sim.core.decisions.iter().any(|d| d.kind == DecisionKind::Squeeze && !d.would)
    );
    let mut sim = Sim::auto();
    sim.learned();
    sim.start_ramp(2, false);
    sim.launch(10.0);
    sim.run(4, bad());
    assert_eq!(sim.levels(), [2, 2, 2]);
    let d = sim.until_done(60, smooth());
    assert!(kinds(&d).contains(&DecisionKind::RampStep));
    let mut best = sim.core.ramp.as_ref().unwrap().best.clone();
    assert!(best.values().any(|&l| l > 0), "held back when the step passed: {best:?}");
    best.insert("c".into(), 1);
    sim.core.ramp.as_mut().unwrap().best.insert("c".into(), 1);
    for a in sim.core.alts.values_mut() {
        a.level = a.top;
    }
    sim.core.stack.extend(["a", "b"].map(|id| Step { id: id.into(), from: 2, to: 3 }));
    sim.core.stack.push(Step { id: "c".into(), from: 0, to: 2 });
    let now = sim.now();
    sim.core.end_ramp(RampEnd::Stopped, now);
    assert_eq!(ramp_end(&sim.core.fresh).map(|e| e.0), Some(RampEnd::Stopped));
    for (id, a) in &sim.core.alts {
        assert_eq!(a.level, best.get(id).copied().unwrap_or(a.top), "{id}");
    }
    assert!(sim.core.stack.iter().all(|s| s.from < sim.core.alts[&s.id].level), "no step that holds nothing");
    assert!(
        sim.core.stack.iter().any(|s| s.id == "c" && s.from == 0),
        "an alt cut back below a step keeps the step that eases it"
    );
    assert!(sim.core.any_level(), "Stop does not let every alt go");
}

#[test]
fn a_ramp_that_ended_on_smoothness_caps_the_room_for_this_main_only() {
    let mut m = Model::default();
    m.keep_ramp(Power::Ac, costs::SavedRamp { n: 4, limit: RoomLimit::Smooth, main_account: 1, at: 0 });
    assert_eq!(m.smooth_limit(Power::Ac, Some(1), 1), Some(4));
    assert_eq!(m.smooth_limit(Power::Ac, Some(2), 1), None, "another MAIN");
    assert_eq!(m.smooth_limit(Power::Battery, Some(1), 1), None, "kept apart by power source");
    m.keep_ramp(Power::Ac, costs::SavedRamp { n: 4, limit: RoomLimit::Ram, main_account: 1, at: 0 });
    assert_eq!(m.smooth_limit(Power::Ac, Some(1), 1), None, "memory is measured live, not from the ramp");
}
