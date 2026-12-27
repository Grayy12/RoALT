use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::decisions::{Context, DecisionKind, Effect, TunerDecision};
use super::sampling::{Input, MainState};
use super::status::{FrameWhy, TunerPhase};
use super::{Alt, BINDS, GAIN, GPU_FULL, RUN_PHASE, RUN_PHASES, Ran, Run, Tuner, TunerCore, lock, secs};
use crate::instances::costs::median;
use crate::model::TunerMode;

pub(super) const FREEZE_MAX: Duration = Duration::from_secs(12);
const RUN_BLOCKS: usize = 3;
const SPREAD_MAX: f64 = 0.08;
const FREEZABLE: f64 = 0.5;
const WITHIN_MIN: f64 = 0.05;

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum CheckVerdict {
    Costs,
    NoCost,
    Noisy,
    TooBusy,
    FewFreezable,
    MainBusy,
    Fleet,
    AutoLaunch,
    Stalled,
    Stopped,
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CheckResult {
    pub verdict: CheckVerdict,
    pub cost_pct: Option<f64>,
    pub spread_pct: Option<f64>,
    pub unfrozen: Vec<i64>,
}

pub(super) fn judge_run(tails: &[Vec<f64>; RUN_PHASES]) -> Ran {
    let noisy = Ran { verdict: CheckVerdict::Noisy, cost: None, spread: None, means: None };
    let Some(m) =
        tails.iter().map(|t| median(t.clone()).filter(|_| t.len() >= RUN_BLOCKS)).collect::<Option<Vec<f64>>>()
    else {
        return noisy;
    };
    let (a, b) = ([m[0], m[2], m[4]], [m[1], m[3]]);
    let mean_a = a.iter().sum::<f64>() / 3.0;
    let mean_b = b.iter().sum::<f64>() / 2.0;
    if mean_a <= 0.0 {
        return noisy;
    }
    let spread = (a.iter().copied().fold(f64::MIN, f64::max) - a.iter().copied().fold(f64::MAX, f64::min)) / mean_a;
    let means = Some((mean_a, mean_b));
    if spread > SPREAD_MAX {
        return Ran { verdict: CheckVerdict::TooBusy, cost: None, spread: Some(spread), means };
    }
    let cost = (mean_a - mean_b) / mean_a;
    let below = m[1] < m[0] && m[1] < m[2] && m[3] < m[2] && m[3] < m[4];
    let verdict = match () {
        _ if below && cost >= GAIN && cost > spread => CheckVerdict::Costs,
        _ if b.iter().all(|x| (x - mean_a).abs() / mean_a <= spread.max(WITHIN_MIN)) => CheckVerdict::NoCost,
        _ => CheckVerdict::Noisy,
    };
    Ran { verdict, cost: (verdict == CheckVerdict::Costs).then_some(cost), spread: Some(spread), means }
}

impl TunerCore {
    pub(super) fn run_guard(&mut self, inp: &Input, gap: bool, now: Instant) {
        let outside = self.outside.take();
        let ok = inp.mode != TunerMode::Off
            && inp.main_account == self.main_account
            && inp.main == MainState::Running(FrameWhy::Ok)
            && self.cpu_only.is_none();
        if self.asked && (!ok || outside.is_some()) {
            self.asked = false;
            let check = CheckResult {
                verdict: outside.unwrap_or(CheckVerdict::MainBusy),
                cost_pct: None,
                spread_pct: None,
                unfrozen: Vec::new(),
            };
            return self.checked(inp, check, None, 0);
        }
        let Some(run) = &self.run else { return };
        let verdict = match () {
            _ if outside.is_some() => outside,
            _ if gap || inp.stale || (run.freezing() && now.saturating_duration_since(run.at) >= FREEZE_MAX) => {
                Some(CheckVerdict::Stalled)
            }
            _ if inp.mode != self.mode => Some(CheckVerdict::Stopped),
            _ if !ok => Some(CheckVerdict::MainBusy),
            _ if fleet(inp) != run.fleet => Some(CheckVerdict::Fleet),
            _ => None,
        };
        if let Some(verdict) = verdict {
            self.end_run(inp, Ran { verdict, cost: None, spread: None, means: None }, now);
        }
    }

    pub(super) fn start_run(&mut self, inp: &Input, now: Instant) {
        let floor = self.floor;
        let binds = |a: &Alt| a.eligible() && !a.refused && a.pre.is_some_and(|p| f64::from(floor) < BINDS * p);
        let total: f64 = self.alts.values().filter_map(|a| a.pre).sum();
        let mut frozen: Vec<String> = self.alts.iter().filter(|(_, a)| binds(a)).map(|(id, _)| id.clone()).collect();
        frozen.sort();
        let held: f64 = self.alts.values().filter(|a| binds(a)).filter_map(|a| a.pre).sum();
        let mut unfrozen: Vec<i64> = self.alts.values().filter(|a| !binds(a)).map(|a| a.account_id).collect();
        unfrozen.sort_unstable();
        unfrozen.dedup();
        self.check = None;
        self.run = Some(Run {
            began: now,
            at: now,
            phase: 0,
            skip: true,
            tails: Default::default(),
            fleet: fleet(inp),
            frozen,
            unfrozen,
        });
        if total <= 0.0 || held / total < FREEZABLE {
            self.end_run(inp, Ran { verdict: CheckVerdict::FewFreezable, cost: None, spread: None, means: None }, now);
        }
    }

    pub(super) fn run_step(&mut self, inp: &Input, tail: Option<f64>, now: Instant) {
        let Some(run) = self.run.as_mut() else { return };
        if let Some(t) = tail {
            match run.skip {
                true => run.skip = false,
                false => run.tails[run.phase].push(t),
            }
        }
        if now.saturating_duration_since(run.at) < RUN_PHASE {
            return;
        }
        if run.phase + 1 < RUN_PHASES {
            (run.phase, run.at, run.skip) = (run.phase + 1, now, true);
            self.levels_at = Some(now);
            return;
        }
        let ran = judge_run(&run.tails);
        self.end_run(inp, ran, now);
    }

    fn end_run(&mut self, inp: &Input, ran: Ran, now: Instant) {
        let Some(run) = self.run.take() else { return };
        self.levels_at = Some(now);
        let effect = ran.means.map(|(a, b)| Effect {
            after_s: secs(now.saturating_duration_since(run.began)),
            tail_before: a,
            tail_after: b,
        });
        let check = CheckResult {
            verdict: ran.verdict,
            cost_pct: ran.cost.map(|c| c * 100.0),
            spread_pct: ran.spread.map(|s| s * 100.0),
            unfrozen: run.unfrozen,
        };
        self.checked(inp, check, effect, run.frozen.len());
    }

    fn checked(&mut self, inp: &Input, check: CheckResult, effect: Option<Effect>, frozen: usize) {
        let context = match () {
            _ if inp.battery == Some(true) => Some(Context::Battery),
            _ if inp.gpu.as_ref().is_some_and(|g| g.main_pct >= GPU_FULL) => Some(Context::MainGpuFull),
            _ => None,
        };
        let d = TunerDecision {
            would: false,
            n: frozen.min(255) as u8,
            check: Some(check),
            effect,
            context,
            ..self.decision(DecisionKind::Checked)
        };
        self.info(d);
    }

    pub(super) fn freeze_until(&self) -> Option<Instant> {
        self.run.as_ref().filter(|r| r.freezing()).map(|r| r.at + FREEZE_MAX)
    }
}

pub(super) fn fleet(inp: &Input) -> Vec<String> {
    let mut ids: Vec<String> = inp.alts.iter().filter(|a| a.exempt.is_none()).map(|a| a.id.clone()).collect();
    ids.sort();
    ids
}

impl Tuner {
    pub fn ask_check(&self) -> Result<(), String> {
        let mut core = lock(&self.core);
        if core.asked || core.run.is_some() {
            return Err(tr!("A Quick check is already running."));
        }
        match core.phase {
            TunerPhase::Off => Err(tr!("Turn the Tuner on first.")),
            TunerPhase::NoAlts => Err(tr!("Start an alt first: Quick check measures what running alts cost MAIN.")),
            TunerPhase::Learning
            | TunerPhase::Steady
            | TunerPhase::Protecting
            | TunerPhase::Easing
            | TunerPhase::NotAlts => match core.cpu_only {
                Some(_) => Err(tr!("Quick check needs MAIN's frame times, and they aren't coming in.")),
                None => {
                    core.asked = true;
                    Ok(())
                }
            },
            _ => Err(tr!("Start MAIN and let it reach a game first.")),
        }
    }

    pub fn running(&self) -> bool {
        let core = lock(&self.core);
        core.asked || core.run.is_some()
    }

    pub fn stop(&self) {
        self.interrupt(CheckVerdict::Stopped);
    }

    pub fn outside_launch(&self) {
        self.interrupt(CheckVerdict::AutoLaunch);
    }

    fn interrupt(&self, why: CheckVerdict) {
        let mut core = lock(&self.core);
        if core.asked || core.run.is_some() || core.ramp.is_some() {
            core.outside = Some(why);
        }
    }
}
