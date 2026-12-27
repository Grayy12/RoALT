use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::decisions::{DecisionKind, TunerDecision};
use super::lease::LAST_TICK;
use super::quick_check::CheckVerdict;
use super::sampling::{Input, MainState};
use super::status::{FrameWhy, RunKind, TunerPhase, TunerRun};
use super::suggestions::TunerPick;
use super::{Alt, GPU_FULL, HOT_PCT, Judged, RUN_PHASE, RUN_PHASES, Ramp, STALE_AFTER, Stage, Tuner, TunerCore, lock};
use crate::instances::costs::RoomLimit;
use crate::launcher::bulk;
use crate::launcher::client;
use crate::model::{FpsSource, Gpu, TunerMode};

const RAMP_SETTLE: Duration = Duration::from_secs(20);
const RAMP_MEASURE: Duration = Duration::from_secs(30);
const RAMP_MEASURE_MAX: Duration = Duration::from_secs(60);
const RAMP_JOIN: Duration = Duration::from_secs(180);
const RAMP_BAD_FOR: Duration = Duration::from_secs(30);
const RAMP_HOT_FOR: Duration = Duration::from_secs(20);
const RAMP_STEP_S: u64 = 90;
const RAMP_LIGHT: u8 = 2;
const RAMP_POLL: Duration = Duration::from_millis(500);
const LADDER: [u16; 5] = [60, 30, 20, 15, 10];

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum RampEnd {
    Smooth,
    Ram,
    Cpu,
    Gpu,
    AllFit,
    Refused,
    NoJoin,
    Stopped,
    Fleet,
    AutoLaunch,
    MainBusy,
    Stalled,
}

impl RampEnd {
    pub(super) fn limit(self) -> Option<RoomLimit> {
        match self {
            RampEnd::Smooth => Some(RoomLimit::Smooth),
            RampEnd::Ram => Some(RoomLimit::Ram),
            RampEnd::Cpu => Some(RoomLimit::Cpu),
            RampEnd::Gpu => Some(RoomLimit::Gpu),
            _ => None,
        }
    }

    fn over(self) -> bool {
        matches!(self, RampEnd::Smooth | RampEnd::Cpu | RampEnd::Gpu)
    }
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum RampTarget {
    Server,
    Game,
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RampPlan {
    pub account_ids: Vec<i64>,
    pub target: RampTarget,
    pub alternate: bool,
    pub close_last: bool,
}

pub(super) fn pick_for(k: usize, lanes: bool) -> TunerPick {
    TunerPick {
        fps_cap: Some(LADDER[k % LADDER.len()]),
        gpu: lanes.then_some(if k.is_multiple_of(2) { Gpu::PowerSaving } else { Gpu::HighPerformance }),
    }
}

pub enum RampWant {
    Launch(i64, Option<TunerPick>),
    Wait,
    Close(String),
    Done,
}

fn held_for(since: Option<Instant>, now: Instant, d: Duration) -> bool {
    since.is_some_and(|t| now.saturating_duration_since(t) >= d)
}

impl TunerCore {
    pub(super) fn run_status(&self, now: Instant) -> Option<TunerRun> {
        let eta = |d: Duration| d.as_secs().min(u64::from(u16::MAX)) as u16;
        if let Some(r) = &self.ramp {
            let of = r.accounts.len();
            let step = (r.next + 1).min(of);
            let left = match &r.stage {
                Stage::Next | Stage::Launching => Duration::from_secs(RAMP_STEP_S),
                Stage::Settle { .. } => RAMP_SETTLE + RAMP_MEASURE,
                Stage::Measure { since, .. } => RAMP_MEASURE.saturating_sub(now.saturating_duration_since(*since)),
            };
            let later = Duration::from_secs(RAMP_STEP_S * (of - step) as u64);
            return Some(TunerRun {
                kind: RunKind::Ramp,
                step: step.min(255) as u8,
                of: of.min(255) as u8,
                eta_s: eta(left + later),
            });
        }
        self.run.as_ref().map(|r| {
            let left = RUN_PHASE * (RUN_PHASES - r.phase) as u32;
            TunerRun {
                kind: RunKind::Check,
                step: r.phase as u8 + 1,
                of: RUN_PHASES as u8,
                eta_s: eta(left.saturating_sub(now.saturating_duration_since(r.at))),
            }
        })
    }

    pub(super) fn ramp_mark(&self) -> Option<(usize, u8)> {
        self.ramp.as_ref().map(|r| {
            let stage = match r.stage {
                Stage::Next => 0,
                Stage::Launching => 1,
                Stage::Settle { since, .. } => 2 + u8::from(since.is_some()),
                Stage::Measure { .. } => 4,
            };
            (r.next, stage)
        })
    }

    pub(super) fn ramp_quiet(&self) -> bool {
        self.ramp
            .as_ref()
            .is_some_and(|r| matches!(r.stage, Stage::Settle { since: Some(_), .. } | Stage::Measure { .. }))
    }

    pub(super) fn start_ramp(&mut self, plan: &RampPlan, lanes: bool) {
        let mut fleet: Vec<String> = self.alts.keys().cloned().collect();
        fleet.sort();
        let auto = self.mode == TunerMode::Auto;
        self.ramp = Some(Ramp {
            accounts: plan.account_ids.clone(),
            picks: (0..plan.account_ids.len()).map(|k| plan.alternate.then(|| pick_for(k, lanes))).collect(),
            next: 0,
            stage: Stage::Next,
            fit: self.alts.values().filter(|a| a.eligible()).count().min(255) as u8,
            fleet,
            ours: Vec::new(),
            seen: Vec::new(),
            best: self.alts.iter().filter(|_| auto).map(|(id, a)| (id.clone(), a.level)).collect(),
            applied: None,
            close_last: plan.close_last,
            failed: None,
            bad: None,
            hot: None,
            gpu: None,
        });
        self.ramp_over = None;
    }

    pub(super) fn want_ramp(&mut self) -> RampWant {
        if let Some(over) = self.ramp_over.take() {
            return over.map_or(RampWant::Done, RampWant::Close);
        }
        let Some(r) = self.ramp.as_mut() else { return RampWant::Done };
        match (&r.stage, r.failed, r.accounts.get(r.next)) {
            (Stage::Next, None, Some(&account)) => {
                r.stage = Stage::Launching;
                RampWant::Launch(account, r.picks.get(r.next).copied().flatten())
            }
            _ => RampWant::Wait,
        }
    }

    pub(super) fn launched(&mut self, got: Result<(String, TunerPick), RampEnd>, now: Instant) {
        let Some(r) = self.ramp.as_mut().filter(|r| matches!(r.stage, Stage::Launching)) else { return };
        match got {
            Ok((id, pick)) => {
                r.ours.push(id.clone());
                r.applied = Some(pick).filter(|p| *p != TunerPick::default());
                r.stage = Stage::Settle { id, began: now, since: None };
            }
            Err(end) => r.failed = Some(end),
        }
    }

    pub(super) fn ramp_guard(&mut self, inp: &Input, gap: bool, now: Instant) {
        let outside = self
            .outside
            .take()
            .map(|v| if v == CheckVerdict::AutoLaunch { RampEnd::AutoLaunch } else { RampEnd::Stopped });
        let ok = inp.main_account == self.main_account
            && inp.main == MainState::Running(FrameWhy::Ok)
            && self.cpu_only.is_none();
        let end = match () {
            _ if outside.is_some() => outside,
            _ if self.ramp.as_ref().is_some_and(|r| r.failed.is_some()) => self.ramp.as_ref().and_then(|r| r.failed),
            _ if inp.mode == TunerMode::Off => Some(RampEnd::Stopped),
            _ if gap || inp.stale => Some(RampEnd::Stalled),
            _ if !ok || self.usual.is_none() => Some(RampEnd::MainBusy),
            _ => self.ramp_fleet(inp),
        };
        if let Some(end) = end {
            self.end_ramp(end, now);
        }
    }

    fn ramp_fleet(&mut self, inp: &Input) -> Option<RampEnd> {
        let r = self.ramp.as_mut()?;
        let running = |id: &String| inp.alts.iter().any(|a| a.id == *id);
        for id in &r.ours {
            if running(id) && !r.seen.contains(id) {
                r.seen.push(id.clone());
            }
        }
        if matches!(r.stage, Stage::Launching) {
            return None;
        }
        let gone: Vec<&String> = r.ours.iter().filter(|id| r.seen.contains(id) && !running(id)).collect();
        let settling = match &r.stage {
            Stage::Settle { id, .. } => Some(id),
            _ => None,
        };
        if !gone.is_empty() {
            return Some(if gone.len() == 1 && settling == gone.first().copied() {
                RampEnd::NoJoin
            } else {
                RampEnd::Fleet
            });
        }
        let mut others: Vec<String> =
            inp.alts.iter().filter(|a| !r.ours.contains(&a.id)).map(|a| a.id.clone()).collect();
        others.sort();
        (others != r.fleet).then_some(RampEnd::Fleet)
    }

    pub(super) fn ramp_step(&mut self, inp: &Input, fresh: Option<bool>, now: Instant) {
        let free: Vec<&Alt> = self.alts.values().filter(|a| a.eligible()).collect();
        let at_top = !free.is_empty() && free.iter().all(|a| a.level >= a.top);
        let light = free.iter().all(|a| a.level <= RAMP_LIGHT);
        let last_bad = self.blocks.back().is_some_and(Judged::bad);
        let smooth = self.blocks.iter().rev().take(3).filter(|j| j.bad()).count() < 2;
        let levels: HashMap<String, u8> = self.alts.iter().map(|(id, a)| (id.clone(), a.level)).collect();
        let running = free.len().min(255) as u8;
        let Some(r) = self.ramp.as_mut() else { return };
        if matches!(r.stage, Stage::Settle { since: Some(_), .. } | Stage::Measure { .. }) {
            if fresh.is_some() {
                r.bad = (last_bad && at_top).then(|| r.bad.unwrap_or(now));
            }
            r.hot = (inp.cpu_pct.is_some_and(|c| c >= HOT_PCT) && at_top).then(|| r.hot.unwrap_or(now));
            r.gpu = inp.gpu.as_ref().is_some_and(|g| g.main_pct >= GPU_FULL).then(|| r.gpu.unwrap_or(now));
            let over = match () {
                _ if inp.ram_full => Some(RampEnd::Ram),
                _ if held_for(r.gpu, now, RAMP_HOT_FOR) => Some(RampEnd::Gpu),
                _ if held_for(r.hot, now, RAMP_HOT_FOR) => Some(RampEnd::Cpu),
                _ if held_for(r.bad, now, RAMP_BAD_FOR) => Some(RampEnd::Smooth),
                _ => None,
            };
            if let Some(end) = over {
                return self.end_ramp(end, now);
            }
        }
        let mut passed = None;
        let mut end = None;
        match &mut r.stage {
            Stage::Settle { id, began, since } => {
                let ready = inp.alts.iter().any(|a| a.id == *id && a.ready);
                *since = if ready { Some(since.unwrap_or(now)) } else { None };
                if held_for(*since, now, RAMP_SETTLE) {
                    r.stage = Stage::Measure { id: id.clone(), since: now };
                } else if since.is_none() && now.saturating_duration_since(*began) >= RAMP_JOIN {
                    end = Some(RampEnd::NoJoin);
                }
            }
            Stage::Measure { id, since } => {
                let long = now.saturating_duration_since(*since);
                if long >= RAMP_MEASURE && smooth && light {
                    passed = Some(id.clone());
                } else if long >= RAMP_MEASURE_MAX {
                    end = Some(RampEnd::Smooth);
                }
            }
            Stage::Next | Stage::Launching => {}
        }
        if let Some(id) = passed {
            (r.best, r.fit, r.next, r.stage) = (levels, running, r.next + 1, Stage::Next);
            let (account, pick, last) =
                (r.accounts.get(r.next - 1).copied(), r.applied.take(), r.next >= r.accounts.len());
            let d = TunerDecision {
                would: false,
                instance_id: Some(id),
                account_id: account,
                n: running,
                pick,
                ..self.decision(DecisionKind::RampStep)
            };
            self.info(d);
            if last {
                end = Some(RampEnd::AllFit);
            }
        }
        if let Some(end) = end {
            self.end_ramp(end, now);
        }
    }

    pub(super) fn end_ramp(&mut self, end: RampEnd, now: Instant) {
        let Some(r) = self.ramp.take() else { return };
        let close = r.ours.last().filter(|_| r.close_last && end.over()).cloned();
        for (id, a) in &mut self.alts {
            if let Some(&best) = r.best.get(id) {
                a.level = a.level.min(best);
            }
        }
        let alts = &self.alts;
        self.stack.retain(|s| alts.get(&s.id).is_some_and(|a| s.from < a.level));
        self.check = None;
        self.levels_at = Some(now);
        let d = TunerDecision { would: false, n: r.fit, ramp: Some(end), ..self.decision(DecisionKind::RampDone) };
        self.info(d);
        self.ramp_over = Some(close);
    }
}

impl Tuner {
    pub fn ask_ramp(&self, plan: &RampPlan, lanes: bool) -> Result<(), String> {
        let mut core = lock(&self.core);
        if core.asked || core.run.is_some() || core.ramp.is_some() {
            return Err(bulk::measuring());
        }
        match core.phase {
            TunerPhase::Off => Err(tr!("Turn the Tuner on first.")),
            TunerPhase::Learning => Err(tr!("Let the Tuner learn what is usual for MAIN first, about 20 seconds.")),
            TunerPhase::Steady
            | TunerPhase::Protecting
            | TunerPhase::Easing
            | TunerPhase::NotAlts
            | TunerPhase::NoAlts => match core.cpu_only {
                Some(_) => Err(tr!("Find my limit needs MAIN's frame times, and they aren't coming in.")),
                None if core.usual.is_none() => {
                    Err(tr!("Let the Tuner learn what is usual for MAIN first, about 20 seconds."))
                }
                None => {
                    core.start_ramp(plan, lanes);
                    Ok(())
                }
            },
            _ => Err(tr!("Start MAIN and let it reach a game first.")),
        }
    }

    fn ramp_stalled(&self) {
        lock(&self.core).end_ramp(RampEnd::Stalled, Instant::now());
    }

    pub fn ramp_want(&self) -> RampWant {
        lock(&self.core).want_ramp()
    }

    pub fn ramp_launched(&self, got: Result<(String, TunerPick), RampEnd>) {
        lock(&self.core).launched(got, Instant::now());
    }
}

pub struct RampLaunch {
    pick: Option<TunerPick>,
}

impl RampLaunch {
    pub fn pick(&self) -> Option<TunerPick> {
        self.pick
    }
}

pub(super) fn applied(asked: Option<TunerPick>, info: &crate::model::LaunchInfo) -> TunerPick {
    let asked = asked.unwrap_or_default();
    TunerPick {
        fps_cap: info.fps_in_force.filter(|_| info.fps_source == FpsSource::Tuner),
        gpu: asked.gpu.filter(|g| info.gpu == Some(*g)),
    }
}

fn ramp_target(s: &crate::App, plan: &RampPlan) -> crate::error::Result<(crate::model::LaunchTarget, bool)> {
    use crate::error::AppError;
    use crate::model::{InstanceState, LaunchTarget};
    let main_account = s.db.main_account()?.ok_or_else(|| AppError::Invalid(tr!("Mark a MAIN first.")))?;
    let streamer = s.db.settings().is_ok_and(|v| v.streamer_mode);
    if plan.account_ids.contains(&main_account) {
        let name = bulk::shown_name(&s.db.effective(main_account)?, streamer);
        return Err(AppError::Invalid(tr!("{name} is your MAIN. Find my limit only launches alts.", name = name)));
    }
    bulk::check_accounts(s, &plan.account_ids, streamer)?;
    if !s.multi.is_active() {
        if !s.db.settings()?.multi_instance {
            return Err(AppError::Invalid(tr!("Turn on multi-instance to launch several accounts.")));
        }
        s.multi.enable()?;
    }
    let main = s.tracker.list().into_iter().find(|i| i.account_id == main_account && i.state == InstanceState::InGame);
    let target = match (main.as_ref().and_then(|m| m.place_id), main.and_then(|m| m.job_id), plan.target) {
        (None, _, _) => return Err(AppError::Invalid(tr!("Start MAIN and let it reach a game first."))),
        (Some(place_id), Some(job_id), RampTarget::Server) => LaunchTarget::Server { place_id, job_id },
        (Some(_), None, RampTarget::Server) => {
            return Err(AppError::Invalid(tr!("MAIN's server isn't known yet. Pick MAIN's game instead.")));
        }
        (Some(place_id), _, RampTarget::Game) => LaunchTarget::Place { place_id, launch_data: None },
    };
    let lanes = plan.alternate
        && crate::instances::gpu::pair().is_some()
        && client::find().is_ok_and(|exe| !client::managed_by_bootstrapper(&exe));
    Ok((target, lanes))
}

pub async fn ramp(
    app: tauri::AppHandle,
    plan: RampPlan,
    started: tokio::sync::oneshot::Sender<crate::error::Result<()>>,
) {
    use tauri::{Emitter, Manager};
    let s = app.state::<crate::App>();
    let measuring = match s.bulk.begin_measuring() {
        Ok(m) => m,
        Err(e) => {
            let _ = started.send(Err(e));
            return;
        }
    };
    let begun = ramp_target(&s, &plan).and_then(|(target, lanes)| {
        s.tuner.ask_ramp(&plan, lanes).map(|_| target).map_err(crate::error::AppError::Invalid)
    });
    let target = match begun {
        Ok(t) => t,
        Err(e) => {
            let _ = started.send(Err(e));
            return;
        }
    };
    let _ = started.send(Ok(()));
    let _ = app.emit("tuner://changed", ());
    log::info!("tuner: Find my limit started with {} account(s)", plan.account_ids.len());
    loop {
        match s.tuner.ramp_want() {
            RampWant::Wait => {
                if lock(&LAST_TICK).is_some_and(|t| t.elapsed() > STALE_AFTER) {
                    s.tuner.ramp_stalled();
                }
                tokio::time::sleep(RAMP_POLL).await;
            }
            RampWant::Launch(account_id, pick) => {
                let got = match crate::commands::launching::no_room(&s, account_id) {
                    Some(_) => Err(RampEnd::Ram),
                    None => crate::commands::launching::launch_tracked(
                        &app,
                        &s,
                        account_id,
                        target.clone(),
                        None,
                        None,
                        true,
                        Some(&RampLaunch { pick }),
                    )
                    .await
                    .map(|(info, i)| (i.id, applied(pick, &info)))
                    .map_err(|e| {
                        log::info!("tuner: Find my limit could not launch account {account_id}: {e}");
                        RampEnd::Refused
                    }),
                };
                s.tuner.ramp_launched(got);
                let _ = app.emit("tuner://changed", ());
            }
            RampWant::Close(id) => {
                if s.tracker
                    .get(&id)
                    .is_some_and(|i| i.held || Some(i.pid) == crate::instances::process::foreground_pid())
                {
                    log::info!("tuner: kept {id} open past the limit: it is held or in front");
                } else if let Err(e) = crate::commands::instances::close_timed(
                    &app,
                    &id,
                    |name| tr!("{name} was closed: it took this PC over its limit.", name = name),
                    "tuner",
                )
                .await
                {
                    log::warn!("tuner: could not close the alt that went over the limit: {e}");
                }
            }
            RampWant::Done => break,
        }
    }
    drop(measuring);
    let _ = app.emit("tuner://changed", ());
}
