use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::decisions::TunerDecision;
use super::learned::LaunchPick;
use super::protect::{Exempt, Levels};
use super::suggestions::TunerSuggestion;
use super::{LOAD_GPU_AGE, Mark, Tuner, lock, only_adapter};
use crate::instances::costs::Room;
use crate::model::{FpsSource, FrameTiming, Gpu, GpuAdapter, Limits, TunerMode};

const SHOWN: usize = 20;

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Tuned {
    pub level: u8,
    pub cap: Option<u8>,
    pub exempt: Option<Exempt>,
}

#[derive(Serialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum TunerPhase {
    Off,
    NoMain,
    MainNotRunning,
    MainHeld,
    MainLoading,
    NoAlts,
    Learning,
    Steady,
    Protecting,
    Easing,
    NotAlts,
    Checking,
    Ramping,
}

#[derive(Serialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum FrameWhy {
    Ok,
    NoAccess,
    Off,
    NoDxgi,
    Minimized,
    Loading,
    Hung,
}

#[derive(Serialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Verdict {
    Smooth,
    Okay,
    Bad,
}

#[derive(Serialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum RunKind {
    Check,
    Ramp,
}

#[derive(Serialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TunerRun {
    pub kind: RunKind,
    pub step: u8,
    pub of: u8,
    pub eta_s: u16,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TunerBrief {
    pub phase: TunerPhase,
    pub held_back: u8,
    pub main_fps: Option<f64>,
    pub main_low: Option<f64>,
}

#[derive(Serialize, TS, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct FrameSecond {
    pub at: i64,
    pub frames: u32,
    pub avg_ms: f64,
    pub p99_ms: f64,
    pub max_ms: f64,
    pub cpu_pct: Option<f64>,
    pub level_sum: u16,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct MainTuning {
    pub instance_id: String,
    pub fps: Option<f64>,
    pub low: Option<f64>,
    pub tail_ms: Option<f64>,
    pub usual_tail_ms: Option<f64>,
    pub verdict: Option<Verdict>,
    pub cap: Option<u16>,
    pub cap_source: FpsSource,
    pub frame_why: FrameWhy,
    pub history: Vec<FrameSecond>,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AltTuning {
    pub instance_id: String,
    pub level: u8,
    pub top: u8,
    pub cap: Option<u8>,
    pub exempt: Option<Exempt>,
    pub cost: Option<f64>,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct GpuLoad {
    pub name: String,
    pub kind: Option<Gpu>,
    pub pct: f64,
}

#[derive(Serialize, TS, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Load {
    pub cpu_pct: Option<f64>,
    pub ram_pct: Option<f64>,
    pub gpus: Vec<GpuLoad>,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TunerStatus {
    pub mode: TunerMode,
    pub phase: TunerPhase,
    pub cpu_only: Option<FrameWhy>,
    pub frame_timing: FrameTiming,
    pub main: Option<MainTuning>,
    pub alts: Vec<AltTuning>,
    pub decisions: Vec<TunerDecision>,
    pub load: Load,
    pub room: Option<Room>,
    pub run: Option<TunerRun>,
    pub suggestion: Option<TunerSuggestion>,
    pub picks: Vec<LaunchPick>,
}

impl Tuner {
    pub fn levels(&self) -> Arc<Levels> {
        lock(&self.levels).clone()
    }

    pub fn pace_hint(&self) -> bool {
        let core = lock(&self.core);
        core.mode == TunerMode::Auto && core.phase == TunerPhase::Protecting
    }

    pub fn status(&self, frame_timing: FrameTiming, load: Load) -> TunerStatus {
        let live = lock(&self.live);
        let picks = lock(&self.store)
            .model
            .as_ref()
            .map(|m| {
                m.launch
                    .iter()
                    .map(|(&universe_id, p)| LaunchPick {
                        universe_id,
                        place_id: p.place_id,
                        fps_cap: p.fps_cap,
                        gpu: p.gpu,
                        at: p.at,
                    })
                    .collect()
            })
            .unwrap_or_default();
        let core = lock(&self.core);
        let main = live.main.as_ref().map(|m| {
            let fps = crate::instances::frames::stats(m.pid);
            let last = core.blocks.back();
            MainTuning {
                instance_id: m.instance_id.clone(),
                fps: fps.map(|f| f.avg),
                low: fps.map(|f| f.low),
                tail_ms: last.map(|j| j.block.tail_ms),
                usual_tail_ms: core.usual.map(|u| u.tail),
                verdict: last.and_then(|j| j.mark).map(|m| match m {
                    Mark::Smooth => Verdict::Smooth,
                    Mark::Okay => Verdict::Okay,
                    Mark::Bad(_) | Mark::Stalled => Verdict::Bad,
                }),
                cap: m.cap,
                cap_source: m.source,
                frame_why: m.why,
                history: live.history.iter().copied().collect(),
            }
        });
        let mut alts: Vec<AltTuning> = core
            .alts
            .iter()
            .map(|(id, a)| AltTuning {
                instance_id: id.clone(),
                level: a.level,
                top: a.top,
                cap: a.cap(core.floor),
                exempt: a.exempt.or(a.refused.then_some(Exempt::Refused)),
                cost: a.pre,
            })
            .collect();
        alts.sort_by(|a, b| a.instance_id.cmp(&b.instance_id));
        TunerStatus {
            mode: core.mode,
            phase: core.phase,
            cpu_only: core.cpu_only,
            frame_timing,
            main,
            alts,
            decisions: core.decisions.iter().rev().take(SHOWN).cloned().collect(),
            load,
            room: live.room,
            run: core.run_status(Instant::now()),
            suggestion: live.suggestion.clone().filter(|_| core.mode != TunerMode::Off),
            picks,
        }
    }

    pub fn mode(&self) -> TunerMode {
        lock(&self.core).mode
    }

    pub fn brief(&self) -> Option<TunerBrief> {
        let pid = lock(&self.live).main.as_ref().map(|m| m.pid);
        let phase = {
            let core = lock(&self.core);
            (core.mode != TunerMode::Off).then_some(core.phase)?
        };
        let fps = pid.and_then(crate::instances::frames::stats);
        Some(TunerBrief {
            phase,
            held_back: self.levels().len().min(255) as u8,
            main_fps: fps.map(|f| f.avg),
            main_low: fps.map(|f| f.low),
        })
    }

    pub fn tuned(
        &self,
        plan: &[(String, u32, u64, Limits)],
        bases: &[(String, Option<u8>)],
        in_force: &[(String, Limits)],
    ) -> HashMap<String, Tuned> {
        let core = lock(&self.core);
        let running = !matches!(
            core.phase,
            TunerPhase::Off | TunerPhase::NoMain | TunerPhase::MainNotRunning | TunerPhase::MainHeld
        );
        if core.mode != TunerMode::Auto || !running {
            return HashMap::new();
        }
        let mut out = HashMap::new();
        for (id, a) in &core.alts {
            let planned = plan.iter().find(|p| p.0 == *id).map(|p| p.3);
            let level = if a.eligible() { a.level } else { 0 };
            let cap = planned.and_then(|p| p.cpu_cap).filter(|_| bases.iter().any(|b| b.0 == *id));
            let held = in_force.iter().find(|f| f.0 == *id).map(|f| f.1);
            let refused =
                level > 0 && planned.is_some_and(|p| held.is_none_or(|h| (h.cpu_cap, h.eco) != (p.cpu_cap, p.eco)));
            let exempt = a.exempt.or(refused.then_some(Exempt::Refused));
            if level > 0 || exempt.is_some() {
                out.insert(id.clone(), Tuned { level, cap, exempt });
            }
        }
        out
    }
}

pub(super) fn gpu_rows(
    adapters: &HashMap<u64, crate::instances::gpu::AdapterUse>,
    pair: Option<&[GpuAdapter; 2]>,
    only: Option<&str>,
) -> Vec<GpuLoad> {
    let pct = |luid: u64| adapters.get(&luid).map_or(0.0, |a| a.pct);
    match (pair, only) {
        (Some(pair), _) => {
            pair.iter().map(|a| GpuLoad { name: a.name.clone(), kind: Some(a.kind), pct: pct(a.luid) }).collect()
        }
        (None, Some(name)) => vec![GpuLoad {
            name: name.to_owned(),
            kind: None,
            pct: adapters.values().map(|a| a.pct).fold(0.0, f64::max),
        }],
        (None, None) => Vec::new(),
    }
}

pub fn load(metrics: &crate::instances::metrics::Sampler, gpus: bool) -> Load {
    let system = metrics.system();
    let gpus = match gpus {
        false => Vec::new(),
        true => {
            let usage = metrics.gpu_fresh(LOAD_GPU_AGE);
            let pair = crate::instances::gpu::pair();
            let only = pair.is_none().then(only_adapter).flatten();
            usage.adapters.as_ref().map(|a| gpu_rows(a, pair, only)).unwrap_or_default()
        }
    };
    Load {
        cpu_pct: system.and_then(|u| u.cpu_pct),
        ram_pct: system.filter(|u| u.mem_total_mb > 0.0).map(|u| u.mem_used_mb / u.mem_total_mb * 100.0),
        gpus,
    }
}
