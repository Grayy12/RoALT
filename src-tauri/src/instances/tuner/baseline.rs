use std::time::{Duration, Instant};

use super::decisions::{Cause, DecisionKind, Relearn, Signal, TunerDecision};
use super::sampling::Input;
use super::status::FrameWhy;
use super::{BLOCK_S, COOL_PCT, HOT_PCT, Judged, MIN_PRESENTING, Mark, TunerCore, Usual};
use crate::instances::costs::median;
use crate::instances::frames::Block;
use crate::model::TunerAim;

const BLOCK_ENDS: Duration = Duration::from_secs(3);
const MIN_JUDGED: u32 = 10;
const KEPT_BLOCKS: usize = 64;
const USUAL_OVER: Duration = Duration::from_secs(120);
const USUAL_BLOCKS: usize = 10;
const STEADY_LEVELS: Duration = Duration::from_secs(10);
const CALM: Duration = Duration::from_secs(16);
const CPU_ONLY_AFTER: Duration = Duration::from_secs(10);
const FRAMES_BACK: u8 = 3;
const HOT_FOR: Duration = Duration::from_secs(5);
const COOL_FOR: Duration = Duration::from_secs(15);
const SHIFT: f64 = 0.25;
const SHIFT_OVER: Duration = Duration::from_secs(60);
const SHIFT_FULL: Duration = Duration::from_secs(56);
const COLLAPSE: f64 = 0.6;
const SEVERE_HITCHES: u32 = 4;
const LOG_SPIKE_MS: f64 = 250.0;

struct Bar {
    avg: f64,
    tail_x: f64,
    tail_ms: f64,
    hitches: u32,
    calm_avg: f64,
    calm_tail: f64,
    rate: f64,
}

fn bar(aim: TunerAim) -> Bar {
    let (avg, tail_x, tail_ms, hitches, calm_avg, calm_tail) = match aim {
        TunerAim::Strict => (0.90, 1.3, 5.0, 2, 0.95, 1.15),
        TunerAim::Balanced => (0.85, 1.5, 8.0, 2, 0.92, 1.25),
        TunerAim::Relaxed => (0.75, 2.0, 12.0, 3, 0.85, 1.5),
    };
    Bar { avg, tail_x, tail_ms, hitches, calm_avg, calm_tail, rate: avg }
}

fn judge(b: &Block, u: Usual, bar: &Bar) -> Mark {
    if b.frames < MIN_PRESENTING {
        return Mark::Stalled;
    }
    let bad = |signal, value, usual, threshold| Mark::Bad(Cause { signal, value, usual, threshold });
    if b.frames < MIN_JUDGED {
        let (fps, usual) = (f64::from(b.frames) / BLOCK_S, 1000.0 / u.avg);
        return if fps < bar.rate * usual { bad(Signal::Rate, fps, usual, bar.rate * usual) } else { Mark::Okay };
    }
    let avg = u.avg / bar.avg;
    if b.avg_ms > avg {
        return bad(Signal::Avg, b.avg_ms, u.avg, avg);
    }
    let tail = (bar.tail_x * u.tail).max(u.tail + bar.tail_ms);
    if b.tail_ms > tail {
        return bad(Signal::Tail, b.tail_ms, u.tail, tail);
    }
    if b.hitches >= bar.hitches {
        return bad(Signal::Hitches, f64::from(b.hitches), 0.0, f64::from(bar.hitches));
    }
    if b.avg_ms <= u.avg / bar.calm_avg && b.tail_ms <= bar.calm_tail * u.tail { Mark::Smooth } else { Mark::Okay }
}

#[derive(Clone, PartialEq)]
pub(super) struct Seen {
    battery: Option<bool>,
    cap: Option<u16>,
    version: Option<String>,
}

impl TunerCore {
    pub(super) fn relearn_on_change(&mut self, inp: &Input) {
        let seen = Seen {
            battery: inp.battery.or(self.seen.as_ref().and_then(|s| s.battery)),
            cap: inp.fps_cap,
            version: inp.version.clone(),
        };
        let why = self.seen.as_ref().and_then(|was| match () {
            _ if was.battery.is_some() && was.battery != seen.battery => Some(Relearn::Power),
            _ if was.cap != seen.cap => Some(Relearn::Cap),
            _ if was.version.is_some() && was.version != seen.version => Some(Relearn::Version),
            _ => None,
        });
        self.seen = Some(seen);
        if let Some(why) = why.filter(|_| self.usual.is_some() || !self.learn.is_empty()) {
            self.relearn(why);
        }
    }

    pub(super) fn relearn(&mut self, why: Relearn) {
        self.warm_ok = why == Relearn::Power;
        self.usual = None;
        self.learn.clear();
        self.recent.clear();
        self.info(TunerDecision { relearn: Some(why), ..self.decision(DecisionKind::Relearned) });
    }

    pub(super) fn take_block(&mut self, inp: &Input, why: FrameWhy, now: Instant) -> Option<bool> {
        if why != FrameWhy::Ok {
            self.valid_run = 0;
        }
        let b = inp.block.filter(|_| why == FrameWhy::Ok)?;
        self.valid_at = Some(now);
        if self.cpu_only.is_some() {
            self.valid_run += 1;
            if self.valid_run >= FRAMES_BACK {
                self.cpu_only = None;
                self.info(self.decision(DecisionKind::FramesBack));
            }
        }
        if inp.log_event && b.max_ms > LOG_SPIKE_MS && b.frames >= MIN_JUDGED {
            return None;
        }
        let mark = self.usual.map(|u| judge(&b, u, &bar(inp.aim)));
        let j = Judged { start: now.checked_sub(BLOCK_ENDS).unwrap_or(now), block: b, mark };
        let bad = j.bad();
        if bad {
            self.last_bad = Some(now);
        }
        self.blocks.push_back(j);
        while self.blocks.len() > KEPT_BLOCKS {
            self.blocks.pop_front();
        }
        Some(bad)
    }

    pub(super) fn cpu_only_entry(&mut self, why: FrameWhy, now: Instant) {
        let since = *self.valid_at.get_or_insert(now);
        if self.cpu_only.is_none() && why != FrameWhy::Ok && now.saturating_duration_since(since) >= CPU_ONLY_AFTER {
            self.cpu_only = Some(why);
            (self.hot, self.cool) = (None, None);
            self.info(self.decision(DecisionKind::CpuOnly));
        }
    }

    pub(super) fn cpu_hot(&mut self, cpu: Option<f64>, now: Instant) -> bool {
        self.hot = if cpu.is_some_and(|c| c >= HOT_PCT) { Some(self.hot.unwrap_or(now)) } else { None };
        self.cool = if cpu.is_some_and(|c| c < COOL_PCT) { Some(self.cool.unwrap_or(now)) } else { None };
        let hot = self.hot.is_some_and(|t| now.saturating_duration_since(t) >= HOT_FOR);
        if hot {
            self.last_bad = Some(now);
        }
        hot
    }

    pub(super) fn severe(&self) -> bool {
        let Some(u) = self.usual else { return false };
        let last: Vec<&Judged> = self.blocks.iter().rev().take(2).collect();
        let two = last.len() == 2;
        let stalled = two && last.iter().all(|j| j.block.frames < MIN_PRESENTING);
        let collapsed = two && last.iter().map(|j| j.fps()).sum::<f64>() / 2.0 < COLLAPSE * 1000.0 / u.avg;
        let hitchy = last.first().is_some_and(|j| j.block.hitches >= SEVERE_HITCHES);
        stalled || collapsed || hitchy
    }

    pub(super) fn calm(&self, now: Instant) -> bool {
        match self.cpu_only {
            Some(_) => self.cool.is_some_and(|t| now.saturating_duration_since(t) >= COOL_FOR),
            None => self.last_bad.is_none_or(|t| now.saturating_duration_since(t) >= CALM),
        }
    }

    pub(super) fn shift(&mut self, now: Instant) {
        let (Some(u), Some(j)) = (self.usual, self.blocks.back().filter(|j| j.block.frames >= MIN_JUDGED)) else {
            return;
        };
        self.recent.push_back((now, j.block.avg_ms));
        while self.recent.front().is_some_and(|r| now.saturating_duration_since(r.0) > SHIFT_OVER) {
            self.recent.pop_front();
        }
        let still = self.levels_at.is_none_or(|t| now.saturating_duration_since(t) >= SHIFT_OVER);
        let full = self.recent.front().is_some_and(|r| now.saturating_duration_since(r.0) >= SHIFT_FULL);
        if still
            && full
            && let Some(m) = median(self.recent.iter().map(|r| r.1).collect())
            && (m - u.avg).abs() / u.avg >= SHIFT
        {
            self.relearn(Relearn::Shift);
        }
    }

    pub(super) fn learn(&mut self, inp: &Input, now: Instant) {
        let Some(j) = self.blocks.back().filter(|j| j.block.frames >= MIN_JUDGED) else { return };
        let (avg, tail) = (j.block.avg_ms, j.block.tail_ms);
        let busy = inp.alt_loading || self.cpu_only.is_some() || self.check.is_some();
        let unsettled = self.last_bad.is_some_and(|t| now.saturating_duration_since(t) < CALM)
            || self.levels_at.is_some_and(|t| now.saturating_duration_since(t) < STEADY_LEVELS);
        if busy || unsettled {
            return;
        }
        self.learn.push_back((now, avg, tail));
        while self.learn.front().is_some_and(|l| now.saturating_duration_since(l.0) > USUAL_OVER) {
            self.learn.pop_front();
        }
        if self.learn.len() < USUAL_BLOCKS {
            return;
        }
        let most = inp.fps_cap.filter(|&c| c > 0).map_or(f64::MAX, |c| 1.5 * 1000.0 / f64::from(c));
        let (Some(avg), Some(tail)) =
            (median(self.learn.iter().map(|l| l.1).collect()), median(self.learn.iter().map(|l| l.2).collect()))
        else {
            return;
        };
        let first = self.usual.is_none();
        self.usual = Some(Usual { avg, tail: tail.min(most) });
        if first {
            self.info(self.decision(DecisionKind::Learned));
        }
    }
}
