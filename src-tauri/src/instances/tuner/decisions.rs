use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::find_limit::RampEnd;
use super::quick_check::CheckResult;
use super::suggestions::TunerPick;
use super::{Tuner, TunerCore, lock};
use crate::model::TunerMode;

const KEPT: usize = 50;

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum DecisionKind {
    Learned,
    Relearned,
    Squeeze,
    Tighten,
    Ease,
    Relapse,
    Released,
    NotAlts,
    Flapping,
    CapRefused,
    CpuOnly,
    FramesBack,
    Paused,
    RateLimited,
    OldCaps,
    Checked,
    RampStep,
    RampDone,
    Suggested,
    Applied,
}

impl DecisionKind {
    pub(super) fn kept(self) -> bool {
        matches!(
            self,
            DecisionKind::Squeeze
                | DecisionKind::Released
                | DecisionKind::NotAlts
                | DecisionKind::Flapping
                | DecisionKind::CapRefused
                | DecisionKind::Checked
                | DecisionKind::RampDone
                | DecisionKind::Applied
        )
    }
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Signal {
    Avg,
    Tail,
    Hitches,
    Rate,
    Cpu,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Cause {
    pub signal: Signal,
    pub value: f64,
    pub usual: f64,
    pub threshold: f64,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Effect {
    pub after_s: u8,
    pub tail_before: f64,
    pub tail_after: f64,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Context {
    Battery,
    MainGpuFull,
    AltLoading,
    Game,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Relearn {
    Power,
    Cap,
    Version,
    NotAlts,
    Shift,
    Asked,
    Hardware,
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TunerDecision {
    pub id: i64,
    pub at_ms: i64,
    pub kind: DecisionKind,
    pub would: bool,
    pub instance_id: Option<String>,
    pub account_id: Option<i64>,
    pub from: u8,
    pub to: u8,
    pub cap: Option<u8>,
    pub n: u8,
    pub cause: Option<Cause>,
    pub effect: Option<Effect>,
    pub context: Option<Context>,
    pub relearn: Option<Relearn>,
    #[serde(default)]
    pub check: Option<CheckResult>,
    #[serde(default)]
    pub ramp: Option<RampEnd>,
    #[serde(default)]
    pub pick: Option<TunerPick>,
}

impl TunerCore {
    pub(super) fn decision(&self, kind: DecisionKind) -> TunerDecision {
        TunerDecision {
            id: 0,
            at_ms: self.at_ms,
            kind,
            would: self.mode == TunerMode::Watch,
            instance_id: None,
            account_id: None,
            from: 0,
            to: 0,
            cap: None,
            n: 0,
            cause: None,
            effect: None,
            context: None,
            relearn: None,
            check: None,
            ramp: None,
            pick: None,
        }
    }

    pub(super) fn info(&mut self, d: TunerDecision) -> i64 {
        let d = TunerDecision { id: self.next_id, ..d };
        self.next_id += 1;
        self.decisions.push_back(d.clone());
        while self.decisions.len() > KEPT {
            self.decisions.pop_front();
        }
        self.fresh.push(d);
        self.next_id - 1
    }
}

impl Tuner {
    pub fn old_caps(&self, n: usize, at_ms: i64) {
        let mut core = lock(&self.core);
        core.at_ms = at_ms;
        let d = TunerDecision { n: n.min(255) as u8, ..core.decision(DecisionKind::OldCaps) };
        core.info(d);
        core.fresh.clear();
    }
}

fn tag<T: Serialize>(v: T) -> String {
    serde_json::to_value(v).ok().and_then(|k| k.as_str().map(str::to_owned)).unwrap_or_default()
}

pub fn activity_detail(d: &TunerDecision) -> Option<String> {
    match d.kind {
        DecisionKind::RampDone => Some(format!("ramp:{}:{}", d.ramp.map(tag).unwrap_or_default(), d.n)),
        DecisionKind::Applied => {
            let p = d.pick.unwrap_or_default();
            Some(format!(
                "pick:{}:{}",
                p.fps_cap.map(|c| c.to_string()).unwrap_or_default(),
                p.gpu.map(tag).unwrap_or_default()
            ))
        }
        _ => None,
    }
}

pub fn keep(db: &crate::storage::Db, d: &TunerDecision) {
    if !d.kind.kept() {
        return;
    }
    match serde_json::to_string(d) {
        Ok(json) => {
            if let Err(e) = db.add_tuner_event(&tag(d.kind), &json, d.at_ms) {
                log::warn!("tuner: could not keep a decision: {e}");
            }
        }
        Err(e) => log::warn!("tuner: could not write a decision: {e}"),
    }
    if let Some(detail) = activity_detail(d) {
        let e = crate::storage::NewEvent {
            at: d.at_ms,
            account_id: d.account_id,
            instance_id: d.instance_id.as_deref(),
            kind: crate::model::ActivityKind::Tuned,
            detail: Some(&detail),
        };
        if let Err(e) = db.add_event(&e) {
            log::warn!("tuner: could not add to Activity: {e}");
        }
    }
}
