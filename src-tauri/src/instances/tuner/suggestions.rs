use std::collections::BTreeMap;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::sampling::AltIn;
use super::{MB, RoomAt, Tuner, lock};
use crate::instances::costs::{self, BucketKey, Confidence, Cost, FpsBucket, Room, RoomLimit, median};
use crate::instances::tracker;
use crate::model::{FpsSource, Gpu, Settings};

const ROOM_GPU_AGE: Duration = Duration::from_secs(30);

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TunerPick {
    pub fps_cap: Option<u16>,
    pub gpu: Option<Gpu>,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct TunerSuggestion {
    pub id: String,
    pub place_id: i64,
    pub universe_id: Option<i64>,
    pub pick: TunerPick,
    pub limit: RoomLimit,
    pub saving_pct: f64,
    pub more: u32,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum SuggestionChoice {
    UseNew,
    Dismiss,
}

impl Tuner {
    pub fn suggestion(&self, id: &str) -> Option<TunerSuggestion> {
        lock(&self.live).suggestion.clone().filter(|g| g.id == id)
    }
}

pub(super) fn room_now(s: &crate::App, r: &RoomAt, next: &BucketKey) -> Option<Room> {
    let to_cores = |pct: f64| pct * f64::from(r.threads) / 100.0;
    let free: Vec<&AltIn> = r.alts.iter().filter(|a| a.exempt.is_none()).collect();
    let live_cost = || {
        let commit_mb =
            median(free.iter().filter_map(|a| r.readings.get(&a.id)).map(|x| x.1.private as f64 / MB).collect())?;
        let cores = median(free.iter().filter_map(|a| a.cpu_pct).map(to_cores).collect())?;
        Some(Cost { cores, commit_mb, gpu: BTreeMap::new(), n: 0, confidence: Confidence::Estimated })
    };
    let guess = || {
        let (commit_mb, cores) = crate::performance::guess_per_client(next.fps.cap());
        Cost { cores, commit_mb, gpu: BTreeMap::new(), n: 0, confidence: Confidence::Estimated }
    };
    let cost = r.model.and_then(|m| m.nearest(r.power, next, r.at_ms)).or_else(live_cost).unwrap_or_else(guess);
    room_with(s, r, next, &cost)
}

fn room_with(s: &crate::App, r: &RoomAt, next: &BucketKey, cost: &Cost) -> Option<Room> {
    let (model, power, readings, alts, main, main_account, threads, at_ms) =
        (r.model, r.power, r.readings, r.alts, r.main, r.main_account, r.threads, r.at_ms);
    let to_cores = |pct: f64| pct * f64::from(threads) / 100.0;
    let free = alts.iter().filter(|a| a.exempt.is_none()).count();
    let system = s.metrics.system()?;
    let p = crate::instances::metrics::pressure()?;
    let lane = crate::instances::gpu::pair().and_then(|p| p.iter().find(|a| a.kind == next.lane));
    let gpu_cost = match lane {
        Some(a) => cost.gpu.get(&a.name).copied(),
        None => cost.gpu.values().copied().reduce(f64::max),
    };
    let gpu_used = gpu_cost.and_then(|_| {
        let usage = s.metrics.gpu_fresh(ROOM_GPU_AGE);
        let adapters = usage.adapters.as_ref()?;
        match lane {
            Some(a) => adapters.get(&a.luid).map(|u| u.pct),
            None => adapters.values().map(|u| u.pct).reduce(f64::max),
        }
    });
    let clients: f64 = readings.values().filter_map(|r| r.0).sum();
    let room = costs::RoomIn {
        threads,
        other_cores: system.cpu_pct.map_or(0.0, |c| to_cores((c - clients).max(0.0))),
        main_cores: main.and_then(|id| readings.get(id)).and_then(|r| r.0).map_or(0.0, to_cores),
        alt_cores: alts.iter().filter_map(|a| a.cpu_pct).map(to_cores).sum(),
        commit_mb: p.commit_mb as f64,
        limit_mb: p.limit_mb as f64,
        avail_mb: p.avail_mb as f64,
        gpu_used,
        gpu_cost,
        smooth_most: model.and_then(|m| m.smooth_limit(power, main_account, at_ms)),
        n: free as u32,
    };
    costs::room(&room, cost)
}

pub(super) fn suggest(
    s: &crate::App,
    v: &Settings,
    r: &RoomAt,
    seen: &[tracker::Seen],
    next: &BucketKey,
    room: Room,
) -> Option<TunerSuggestion> {
    let model = r.model?;
    let alts: Vec<&tracker::Seen> = seen.iter().filter(|c| Some(c.account_id) != r.main_account).collect();
    let places: Vec<i64> = alts.iter().filter_map(|c| c.place_id).collect();
    let &place_id = places.iter().max_by_key(|&&p| (places.iter().filter(|&&q| q == p).count(), p))?;
    let playing: Vec<&tracker::Seen> = alts.into_iter().filter(|c| c.place_id == Some(place_id)).collect();
    let universe_id = crate::launcher::known_universe(place_id).or_else(|| playing.iter().find_map(|c| c.universe_id));
    if universe_id.is_some_and(|u| model.launch.contains_key(&u))
        || model.launch.values().any(|p| p.place_id == Some(place_id))
    {
        return None;
    }
    let rules = s.db.game_rules().inspect_err(|e| log::debug!("tuner: could not read game rules: {e}")).ok()?;
    let rule = universe_id.and_then(|u| rules.get(&u)).map(|g| &g.profile);
    let tunable: Vec<(&tracker::Seen, Gpu)> = playing
        .into_iter()
        .filter_map(|c| {
            let account =
                s.db.effective(c.account_id)
                    .inspect_err(|e| log::debug!("tuner: could not read account {}: {e}", c.account_id))
                    .ok()?;
            (!account.full_quality).then(|| (c, crate::performance::layered(v, rule, account.profile.as_ref()).gpu))
        })
        .collect();
    let &(first, gpu) = tunable.first()?;
    let free_fps = tunable.iter().any(|(c, _)| matches!(c.fps_source, FpsSource::Roblox | FpsSource::Tuner));
    let pair = crate::instances::gpu::pair().is_some();
    let free_lane = pair && tunable.iter().any(|&(_, g)| g == Gpu::Auto);
    let now = BucketKey {
        fps: if free_fps { FpsBucket::Free } else { FpsBucket::of(first.fps_in_force.map(u32::from)) },
        lane: if pair && !free_lane { gpu } else { Gpu::Auto },
        window: next.window,
    };
    let more = |k: &BucketKey, c: &Cost| room_with(s, r, k, c).map(|x| x.more);
    let l = model.lighter(r.power, &now, free_fps, free_lane, room.limit, room.more, more, r.at_ms)?;
    let pick = TunerPick {
        fps_cap: (l.key.fps != now.fps).then(|| l.key.fps.cap()).flatten(),
        gpu: (l.key.lane != now.lane).then_some(l.key.lane),
    };
    let id = format!("{place_id}/{}", l.key.id());
    (pick != TunerPick::default() && !model.hidden(&id, r.at_ms)).then(|| TunerSuggestion {
        id,
        place_id,
        universe_id,
        pick,
        limit: room.limit,
        saving_pct: (l.saving * 100.0).max(0.0),
        more: l.more,
    })
}
