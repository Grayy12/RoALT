use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::decisions::{Cause, Context, DecisionKind, Effect, Relearn, Signal, TunerDecision};
use super::sampling::Input;
use super::{
    BINDS, COOL_PCT, Check, GAIN, GPU_FULL, HOLD, HOT_PCT, Judged, Mark, Step, TunerCore, cap_at, floor_of, secs,
};
use crate::instances::costs::median;
use crate::model::{Limits, TunerMode};

const EFFECT_AT: Duration = Duration::from_secs(12);
pub(super) const EFFECT_GAP: Duration = Duration::from_secs(2);
pub(super) const EFFECT_BLOCKS: usize = 4;
const BEFORE_BLOCKS: usize = 5;
const LOCKOUT: Duration = Duration::from_secs(300);
const LOCKOUT_CALM: Duration = Duration::from_secs(60);
pub(super) const HOLD_MAX: Duration = Duration::from_secs(600);
const HOLD_RESET: Duration = Duration::from_secs(600);
const RELAPSE: Duration = Duration::from_secs(20);
const EASE_GAP: Duration = Duration::from_secs(10);
const FLAPS: usize = 3;
const FLAP_OVER: Duration = Duration::from_secs(300);
pub(super) const BUDGET: usize = 12;
const BUDGET_OVER: Duration = Duration::from_secs(60);
const RATE_FREEZE: Duration = Duration::from_secs(60);
const PRE_OVER: Duration = Duration::from_secs(10);
const GPU_BUSY: f64 = 90.0;

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Exempt {
    Held,
    Foreground,
    FullQuality,
    Loading,
    Hung,
    Manual,
    Refused,
    Bench,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lv {
    pub level: u8,
    pub cap: Option<u8>,
}

pub type Levels = HashMap<String, Lv>;

pub(super) fn top_of(pre: Option<f64>, floor: u8, uncapped: bool) -> u8 {
    let Some(pre) = pre.filter(|_| !uncapped) else { return 1 };
    let two = cap_at(pre, 2, floor);
    match f64::from(two) < BINDS * pre {
        false => 1,
        true if cap_at(pre, 3, floor) < two => 3,
        true => 2,
    }
}

pub fn exempt_of(
    held: bool,
    full_quality: bool,
    loads: bool,
    hung: bool,
    front: bool,
    manual: &Limits,
) -> Option<Exempt> {
    if held {
        Some(Exempt::Held)
    } else if full_quality {
        Some(Exempt::FullQuality)
    } else if loads {
        Some(Exempt::Loading)
    } else if hung {
        Some(Exempt::Hung)
    } else if front {
        Some(Exempt::Foreground)
    } else if manual.cpu_cap.is_some() || manual.affinity.is_some() {
        Some(Exempt::Manual)
    } else {
        None
    }
}

impl TunerCore {
    pub(super) fn sync_alts(&mut self, inp: &Input, now: Instant) {
        self.floor = floor_of(inp.threads);
        self.alts.retain(|id, _| inp.alts.iter().any(|a| a.id == *id));
        let alts = &self.alts;
        self.stack.retain(|s| alts.contains_key(&s.id));
        let mut refused = Vec::new();
        let measuring = self.run.is_some();
        for a in &inp.alts {
            let alt = self.alts.entry(a.id.clone()).or_default();
            if alt.exempt.is_some() && a.exempt.is_none() {
                alt.seen.clear();
                alt.pre = None;
            }
            (alt.account_id, alt.exempt) = (a.account_id, a.exempt);
            if let Some(p) = a.cpu_pct.filter(|_| alt.level == 0 && !measuring) {
                alt.seen.push_back((now, p));
                while alt.seen.len() > 1
                    && alt.seen.front().is_some_and(|s| now.saturating_duration_since(s.0) > PRE_OVER)
                {
                    alt.seen.pop_front();
                }
                alt.pre = median(alt.seen.iter().map(|s| s.1).collect());
            }
            alt.top = top_of(alt.pre, self.floor, a.uncapped);
            alt.level = alt.level.min(alt.top);
            if a.uncapped && !alt.refused {
                alt.refused = true;
                refused.push((a.id.clone(), a.account_id));
            }
        }
        if self.mode == TunerMode::Auto {
            for (id, account) in refused {
                let d = TunerDecision {
                    instance_id: Some(id),
                    account_id: Some(account),
                    to: 1,
                    ..self.decision(DecisionKind::CapRefused)
                };
                self.info(d);
            }
        }
    }

    pub(super) fn locked(&self, now: Instant) -> bool {
        self.lockout.is_some_and(|t| {
            now.saturating_duration_since(t) < LOCKOUT
                && self.last_bad.is_some_and(|b| now.saturating_duration_since(b) < LOCKOUT_CALM)
        })
    }

    pub(super) fn act(&mut self, inp: &Input, trigger: bool, severe: bool, now: Instant) {
        if inp.alt_loading {
            self.check = None;
        }
        if trigger {
            self.next_ease = None;
            if let Some((_, step)) =
                self.last_ease.take().filter(|(at, _)| now.saturating_duration_since(*at) <= RELAPSE)
            {
                return self.relapse(step, now);
            }
            if self.check.is_none() {
                if !self.locked(now) || inp.alt_loading {
                    self.squeeze(inp, severe, now);
                }
                return;
            }
        }
        if let Some(c) = self.check {
            if now >= c.at + EFFECT_AT {
                self.evaluate(inp, c, now);
            }
            return;
        }
        if !self.calm(now) {
            return;
        }
        if self.last_bad.is_none_or(|t| now.saturating_duration_since(t) >= HOLD_RESET) {
            self.hold = HOLD;
        }
        match self.mode {
            TunerMode::Watch if self.any_level() => {
                self.reset(now);
                self.info(self.decision(DecisionKind::Released));
            }
            TunerMode::Watch => {}
            _ => self.ease(now),
        }
    }

    fn squeeze(&mut self, inp: &Input, severe: bool, now: Instant) {
        let cpu_only = self.cpu_only.is_some();
        let raised: Vec<(String, u8, u8, f64)> = self
            .alts
            .iter()
            .filter(|(_, a)| a.eligible())
            .filter_map(|(id, a)| {
                let top = if cpu_only { a.top.min(2) } else { a.top };
                let want = (a.level.max(2) + u8::from(severe)).min(top);
                (want > a.level).then(|| (id.clone(), a.level, want, a.pre.unwrap_or(0.0)))
            })
            .collect();
        if raised.is_empty() {
            return;
        }
        let cause = match cpu_only {
            true => inp.cpu_pct.map(|c| Cause { signal: Signal::Cpu, value: c, usual: COOL_PCT, threshold: HOT_PCT }),
            false => self.blocks.iter().rev().find_map(|j| match j.mark {
                Some(Mark::Bad(c)) => Some(c),
                Some(Mark::Stalled) => Some(Cause {
                    signal: Signal::Rate,
                    value: j.fps(),
                    usual: self.usual.map_or(0.0, |u| 1000.0 / u.avg),
                    threshold: 0.0,
                }),
                _ => None,
            }),
        };
        let context = inp.alt_loading.then_some(Context::AltLoading);
        let d = TunerDecision { cause, context, ..self.group(DecisionKind::Squeeze, &raised) };
        let Some(id) = self.act_on(d, now) else { return };
        self.raise(raised, now);
        let last = || self.blocks.iter().rev().take(BEFORE_BLOCKS);
        let before = median(last().filter(|j| j.bad()).map(Judged::tail).collect())
            .or_else(|| median(last().map(Judged::tail).collect()));
        if self.mode == TunerMode::Auto
            && !cpu_only
            && !inp.alt_loading
            && let Some(before) = before
        {
            self.check = Some(Check { at: now, before, round: 0, decision: id });
        }
    }

    fn raise(&mut self, mut raised: Vec<(String, u8, u8, f64)>, now: Instant) {
        raised.sort_by(|a, b| b.3.total_cmp(&a.3).then_with(|| b.0.cmp(&a.0)));
        for (id, from, to, _) in raised {
            if let Some(a) = self.alts.get_mut(&id) {
                a.level = to;
                self.stack.push(Step { id, from, to });
            }
        }
        self.levels_at = Some(now);
    }

    fn evaluate(&mut self, inp: &Input, c: Check, now: Instant) {
        let after: Vec<f64> = self.blocks.iter().filter(|j| j.start >= c.at + EFFECT_GAP).map(Judged::tail).collect();
        if after.len() < EFFECT_BLOCKS {
            return;
        }
        self.check = None;
        let tail_after = median(after).unwrap_or(c.before);
        let effect = Effect { after_s: secs(now.saturating_duration_since(c.at)), tail_before: c.before, tail_after };
        if let Some(d) = self.decisions.iter_mut().find(|d| d.id == c.decision) {
            d.effect = Some(effect);
        }
        let gain = if c.before > 0.0 { (c.before - tail_after) / c.before } else { 0.0 };
        let bad = self.blocks.iter().rev().take(2).any(Judged::bad);
        match () {
            _ if gain >= GAIN && !bad => {}
            _ if gain >= GAIN => self.tighten(inp, c.round, tail_after, effect, now),
            _ => self.not_alts(inp, effect, now),
        }
    }

    fn tighten(&mut self, inp: &Input, round: u8, before: f64, effect: Effect, now: Instant) {
        let gpu = inp.gpu.as_ref().filter(|g| g.main_pct >= GPU_BUSY && inp.cpu_pct.is_some_and(|c| c < COOL_PCT));
        let mut room: Vec<(String, u8, u8, f64)> = self
            .alts
            .iter()
            .filter(|(_, a)| a.eligible() && a.level < a.top)
            .map(|(id, a)| {
                (
                    id.clone(),
                    a.level,
                    a.top,
                    gpu.map_or(a.pre.unwrap_or(0.0), |g| g.alts.get(id).copied().unwrap_or(0.0)),
                )
            })
            .collect();
        if round == 0 {
            room.sort_by(|a, b| b.3.total_cmp(&a.3).then_with(|| a.0.cmp(&b.0)));
            room.truncate(room.len().div_ceil(2));
        }
        if room.is_empty() {
            return;
        }
        let d = TunerDecision { effect: Some(effect), ..self.group(DecisionKind::Tighten, &room) };
        let Some(id) = self.act_on(d, now) else { return };
        self.raise(room, now);
        self.check = Some(Check { at: now, before, round: round.saturating_add(1), decision: id });
    }

    fn not_alts(&mut self, inp: &Input, effect: Effect, now: Instant) {
        let context = match () {
            _ if inp.battery == Some(true) => Context::Battery,
            _ if inp.gpu.as_ref().is_some_and(|g| g.main_pct >= GPU_FULL) => Context::MainGpuFull,
            _ => Context::Game,
        };
        let down: Vec<(String, u8, u8, f64)> = self
            .alts
            .iter()
            .filter(|(_, a)| a.level > 0)
            .map(|(id, a)| (id.clone(), a.level, 1, a.pre.unwrap_or(0.0)))
            .collect();
        let d =
            TunerDecision { effect: Some(effect), context: Some(context), ..self.group(DecisionKind::NotAlts, &down) };
        if self.act_on(d, now).is_none() {
            return;
        }
        self.stack.clear();
        self.raise(down.into_iter().map(|(id, _, _, pre)| (id, 0, 1, pre)).collect(), now);
        self.lockout = Some(now);
        if self.ramp.is_none() {
            self.relearn(Relearn::NotAlts);
        }
    }

    fn relapse(&mut self, step: Step, now: Instant) {
        let Some(a) = self.alts.get(&step.id) else { return };
        let d = TunerDecision {
            instance_id: Some(step.id.clone()),
            account_id: Some(a.account_id),
            from: a.level,
            to: step.to,
            n: 1,
            ..self.decision(DecisionKind::Relapse)
        };
        if self.act_on(d, now).is_none() {
            return;
        }
        if let Some(a) = self.alts.get_mut(&step.id) {
            a.level = step.to;
            a.pinned = Some(now + self.hold);
        }
        self.stack.push(step);
        self.hold = (self.hold * 2).min(HOLD_MAX);
        self.levels_at = Some(now);
    }

    fn ease(&mut self, now: Instant) {
        if self.stack.is_empty() || now < *self.next_ease.get_or_insert(now) {
            return;
        }
        let alts = &self.alts;
        let free = |s: &Step| {
            alts.get(&s.id).is_some_and(|a| {
                a.pinned.is_none_or(|p| now >= p)
                    && a.eased.is_none_or(|t| now.saturating_duration_since(t) >= EASE_GAP)
            })
        };
        let Some(i) = self.stack.iter().rposition(free) else { return };
        let Some(a) = self.alts.get(&self.stack[i].id) else { return };
        let to = self.stack[i].from.min(a.level);
        let d = TunerDecision {
            instance_id: Some(self.stack[i].id.clone()),
            account_id: Some(a.account_id),
            from: a.level,
            to,
            n: 1,
            ..self.decision(DecisionKind::Ease)
        };
        if self.act_on(d, now).is_none() {
            return;
        }
        let step = self.stack.remove(i);
        if let Some(a) = self.alts.get_mut(&step.id) {
            (a.level, a.eased, a.pinned) = (to, Some(now), None);
        }
        self.last_ease = Some((now, step));
        self.next_ease = Some(now + self.hold);
        self.levels_at = Some(now);
        if !self.any_level() {
            self.stack.clear();
            self.released(now);
        }
    }

    fn released(&mut self, now: Instant) {
        self.info(self.decision(DecisionKind::Released));
        self.releases.push_back(now);
        while self.releases.front().is_some_and(|t| now.saturating_duration_since(*t) > FLAP_OVER) {
            self.releases.pop_front();
        }
        if self.releases.len() >= FLAPS {
            self.releases.clear();
            self.hold = HOLD_MAX;
            self.info(self.decision(DecisionKind::Flapping));
        }
    }

    fn group(&self, kind: DecisionKind, steps: &[(String, u8, u8, f64)]) -> TunerDecision {
        let one = steps.first().filter(|_| steps.len() == 1);
        TunerDecision {
            instance_id: one.map(|s| s.0.clone()),
            account_id: one.and_then(|s| self.alts.get(&s.0)).map(|a| a.account_id),
            from: steps.iter().map(|s| s.1).min().unwrap_or(0),
            to: steps.iter().map(|s| s.2).max().unwrap_or(0),
            cap: one.filter(|s| s.2 >= 2).and_then(|s| Some(cap_at(self.alts.get(&s.0)?.pre?, s.2, self.floor))),
            n: steps.len().min(255) as u8,
            ..self.decision(kind)
        }
    }

    pub(super) fn act_on(&mut self, d: TunerDecision, now: Instant) -> Option<i64> {
        if self.acted {
            return None;
        }
        self.acted = true;
        let id = self.info(d);
        self.budget.push_back(now);
        while self.budget.front().is_some_and(|t| now.saturating_duration_since(*t) > BUDGET_OVER) {
            self.budget.pop_front();
        }
        if self.budget.len() > BUDGET {
            self.budget.clear();
            self.rate_frozen = Some(now + RATE_FREEZE);
            self.info(self.decision(DecisionKind::RateLimited));
        }
        Some(id)
    }

    pub fn levels(&self) -> Levels {
        if let Some(run) = self.run.as_ref().filter(|r| r.freezing()) {
            let auto = self.mode == TunerMode::Auto;
            return run
                .fleet
                .iter()
                .filter_map(|id| {
                    let a = self.alts.get(id)?;
                    let cap =
                        run.frozen.contains(id).then_some(self.floor).or_else(|| a.cap(self.floor).filter(|_| auto));
                    Some((id.clone(), Lv { level: if auto { a.level.max(1) } else { 1 }, cap }))
                })
                .collect();
        }
        if self.mode != TunerMode::Auto {
            return Levels::new();
        }
        self.alts
            .iter()
            .filter(|(_, a)| a.level > 0 && a.eligible())
            .map(|(id, a)| (id.clone(), Lv { level: a.level, cap: a.cap(self.floor) }))
            .collect()
    }
}
