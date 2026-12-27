use std::time::Instant;

use serde::Serialize;
use ts_rs::TS;

use super::decisions::{DecisionKind, Relearn, TunerDecision};
use super::suggestions::{TunerPick, TunerSuggestion};
use super::{Store, Tuner, lock, on_battery, only_adapter};
use crate::instances::costs::{self, FpsBucket, Model, Power, Window};
use crate::model::Gpu;

#[derive(Serialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct LaunchPick {
    pub universe_id: i64,
    pub place_id: Option<i64>,
    pub fps_cap: Option<u16>,
    pub gpu: Option<Gpu>,
    pub at: i64,
}

impl Store {
    pub(super) fn load(&mut self, s: &crate::App, threads: u32) {
        if self.model.is_some() {
            return;
        }
        let Some(ram_mb) = s.metrics.system().map(|u| u.mem_total_mb).filter(|&mb| mb > 0.0) else { return };
        let gpus = match crate::instances::gpu::pair() {
            Some(pair) => pair.iter().map(|a| a.name.clone()).collect(),
            None => only_adapter().map(str::to_owned).into_iter().collect(),
        };
        let raw = s.db.setting_value(costs::MODEL_KEY).unwrap_or_else(|e| {
            log::warn!("tuner: could not read what it learned: {e}");
            None
        });
        let stored = raw.and_then(|r| {
            serde_json::from_str::<Model>(&r)
                .inspect_err(|e| log::warn!("tuner: what it learned is unreadable, starting over: {e}"))
                .ok()
        });
        let (model, reset) = stored.unwrap_or_default().for_pc(costs::Fingerprint { threads, ram_mb, gpus });
        self.model = Some(model);
        self.dirty |= reset;
        self.new_hardware |= reset;
    }

    pub(super) fn save(&mut self, s: &crate::App, now: Instant) {
        let Some(model) = self.model.as_ref() else { return };
        match serde_json::to_string(model) {
            Ok(raw) => {
                if let Err(e) = s.db.set_setting_value(costs::MODEL_KEY, Some(&raw)) {
                    log::warn!("tuner: could not keep what it learned: {e}");
                }
            }
            Err(e) => log::warn!("tuner: could not write what it learned: {e}"),
        }
        (self.dirty, self.saved) = (false, Some(now));
    }
}

impl Tuner {
    pub fn forget(&self, db: &crate::storage::Db, at_ms: i64) -> crate::error::Result<()> {
        let mut live = lock(&self.live);
        let mut store = lock(&self.store);
        let stored = db.setting_value(costs::MODEL_KEY)?.and_then(|raw| serde_json::from_str::<Model>(&raw).ok());
        let kept = Model { launch: stored.map(|m| m.launch).unwrap_or_default(), ..Model::default() };
        let raw = (!kept.launch.is_empty())
            .then(|| serde_json::to_string(&kept))
            .transpose()
            .map_err(|e| crate::error::AppError::Storage(e.to_string()))?;
        db.set_setting_value(costs::MODEL_KEY, raw.as_deref())?;
        *store = Store::default();
        live.steady.clear();
        (live.suggestion, live.suggested) = (None, None);
        drop(store);
        drop(live);
        self.forget_usual(at_ms);
        Ok(())
    }

    pub fn launch_pick(&self, s: &crate::App, universe: i64) -> Option<TunerPick> {
        let mut store = lock(&self.store);
        store.load(s, crate::commands::performance::cores());
        store.model.as_ref()?.launch.get(&universe).map(|p| TunerPick { fps_cap: p.fps_cap, gpu: p.gpu })
    }

    pub fn has_picks(&self, s: &crate::App) -> bool {
        let mut store = lock(&self.store);
        store.load(s, crate::commands::performance::cores());
        store.model.as_ref().is_some_and(|m| !m.launch.is_empty())
    }

    pub fn use_pick(
        &self,
        s: &crate::App,
        g: &TunerSuggestion,
        universe: i64,
        at_ms: i64,
    ) -> crate::error::Result<TunerDecision> {
        let mut live = lock(&self.live);
        let mut store = lock(&self.store);
        store.load(s, crate::commands::performance::cores());
        let Some(model) = store.model.as_mut() else {
            return Err(crate::error::AppError::Invalid(tr!(
                "The Tuner can't read what it learned right now. Try again in a moment."
            )));
        };
        model.launch.insert(
            universe,
            costs::SavedPick { fps_cap: g.pick.fps_cap, gpu: g.pick.gpu, place_id: Some(g.place_id), at: at_ms },
        );
        store.save(s, Instant::now());
        (live.suggestion, live.suggested) = (None, None);
        drop(store);
        drop(live);
        let mut core = lock(&self.core);
        core.at_ms = at_ms;
        let d = TunerDecision { would: false, pick: Some(g.pick), ..core.decision(DecisionKind::Applied) };
        let id = core.info(d.clone());
        core.fresh.retain(|f| f.id != id);
        Ok(TunerDecision { id, ..d })
    }

    pub fn dismiss(&self, s: &crate::App, id: &str, at_ms: i64) {
        let mut live = lock(&self.live);
        let mut store = lock(&self.store);
        if let Some(model) = store.model.as_mut() {
            model.hide(id, at_ms);
            store.save(s, Instant::now());
        }
        (live.suggestion, live.suggested) = (None, None);
    }

    pub fn remove_pick(&self, s: &crate::App, universe: i64) -> bool {
        let mut store = lock(&self.store);
        store.load(s, crate::commands::performance::cores());
        let removed = store.model.as_mut().is_some_and(|m| m.launch.remove(&universe).is_some());
        if removed {
            store.save(s, Instant::now());
        }
        removed
    }

    pub(super) fn forget_usual(&self, at_ms: i64) {
        let mut core = lock(&self.core);
        core.at_ms = at_ms;
        core.reset(Instant::now());
        core.forget();
        let d = TunerDecision { relearn: Some(Relearn::Asked), ..core.decision(DecisionKind::Relearned) };
        core.info(d);
        core.fresh.clear();
    }

    pub fn preset_costs(&self, s: &crate::App) -> [Option<(f64, f64)>; 3] {
        let mut store = lock(&self.store);
        store.load(s, crate::commands::performance::cores());
        let Some(model) = store.model.as_ref() else { return [None; 3] };
        let (power, at_ms) = (Power::of(on_battery()), crate::commands::now_ms());
        [(FpsBucket::To10, Window::Micro), (FpsBucket::To30, Window::Shown), (FpsBucket::Free, Window::Shown)]
            .map(|(fps, window)| model.preset_cost(power, fps, window, at_ms))
    }
}
