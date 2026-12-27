#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::model::Gpu;

pub const MODEL_KEY: &str = "tuner_model";
pub const STEADY_FOR: Duration = Duration::from_secs(30);
const KEPT_WINDOWS: usize = 20;
const KEPT_BUCKETS: usize = 48;
const MEASURED_FROM: usize = 5;
const FRESH_MS: i64 = 30 * 24 * 3_600_000;
const SAME_RAM: f64 = 0.02;
const CPU_ROOM: f64 = 0.85;
const COMMIT_ROOM: f64 = 0.90;
const COMMIT_SPARE_MB: f64 = 1024.0;
const AVAIL_SPARE_MB: f64 = 1536.0;
const GPU_ROOM: f64 = 85.0;
const GPU_COUNTS_FROM: f64 = 0.5;
const SMOOTH_MINUTES: f64 = 10.0;
const SMOOTH_EPISODES: f64 = 1.0;
const CORE_TICKS: f64 = 1e7;
const SAVING: f64 = 0.20;
const ROOM_GAIN: u32 = 1;
const HIDE_MS: i64 = 24 * 3_600_000;

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Confidence {
    Measured,
    Estimated,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum RoomLimit {
    Cpu,
    Ram,
    Gpu,
    Smooth,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Room {
    pub more: u32,
    pub limit: RoomLimit,
    pub confidence: Confidence,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "camelCase")]
pub enum Power {
    Ac,
    Battery,
}

impl Power {
    pub fn of(battery: Option<bool>) -> Power {
        if battery == Some(true) { Power::Battery } else { Power::Ac }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FpsBucket {
    To10,
    To20,
    To30,
    To60,
    Free,
}

impl FpsBucket {
    const ALL: [FpsBucket; 5] = [FpsBucket::To10, FpsBucket::To20, FpsBucket::To30, FpsBucket::To60, FpsBucket::Free];

    pub fn of(cap: Option<u32>) -> FpsBucket {
        match cap.filter(|&c| c > 0) {
            Some(0..=10) => FpsBucket::To10,
            Some(11..=20) => FpsBucket::To20,
            Some(21..=30) => FpsBucket::To30,
            Some(31..=60) => FpsBucket::To60,
            _ => FpsBucket::Free,
        }
    }

    fn id(self) -> &'static str {
        match self {
            FpsBucket::To10 => "10",
            FpsBucket::To20 => "20",
            FpsBucket::To30 => "30",
            FpsBucket::To60 => "60",
            FpsBucket::Free => "free",
        }
    }

    pub fn cap(self) -> Option<u16> {
        match self {
            FpsBucket::To10 => Some(10),
            FpsBucket::To20 => Some(20),
            FpsBucket::To30 => Some(30),
            FpsBucket::To60 => Some(60),
            FpsBucket::Free => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Window {
    Shown,
    Minimized,
    Micro,
}

impl Window {
    const ALL: [Window; 3] = [Window::Shown, Window::Minimized, Window::Micro];

    pub fn of(minimized: bool, micro: bool) -> Window {
        match (minimized, micro) {
            (true, _) => Window::Minimized,
            (false, true) => Window::Micro,
            _ => Window::Shown,
        }
    }

    fn id(self) -> &'static str {
        match self {
            Window::Shown => "shown",
            Window::Minimized => "minimized",
            Window::Micro => "micro",
        }
    }
}

fn lane_id(g: Gpu) -> &'static str {
    match g {
        Gpu::Auto => "auto",
        Gpu::PowerSaving => "powerSaving",
        Gpu::HighPerformance => "highPerformance",
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BucketKey {
    pub fps: FpsBucket,
    pub lane: Gpu,
    pub window: Window,
}

impl BucketKey {
    pub fn id(&self) -> String {
        format!("{}/{}/{}", self.fps.id(), lane_id(self.lane), self.window.id())
    }

    fn parse(id: &str) -> Option<BucketKey> {
        let mut parts = id.split('/');
        let (fps, lane, window) = (parts.next()?, parts.next()?, parts.next()?);
        if parts.next().is_some() {
            return None;
        }
        Some(BucketKey {
            fps: FpsBucket::ALL.into_iter().find(|f| f.id() == fps)?,
            lane: [Gpu::Auto, Gpu::PowerSaving, Gpu::HighPerformance].into_iter().find(|&g| lane_id(g) == lane)?,
            window: Window::ALL.into_iter().find(|w| w.id() == window)?,
        })
    }

    fn matches(id: &str, fps: FpsBucket, window: Window) -> bool {
        let mut parts = id.split('/');
        parts.next() == Some(fps.id()) && parts.nth(1) == Some(window.id())
    }
}

pub fn lane(asked: Option<Gpu>, got: Option<&str>, pair: Option<&[crate::model::GpuAdapter; 2]>) -> Option<Gpu> {
    match asked.unwrap_or_default() {
        Gpu::Auto => Some(Gpu::Auto),
        want => {
            let name = &pair?.iter().find(|a| a.kind == want)?.name;
            (got? == name).then_some(want)
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sample {
    pub cores: f64,
    pub commit_mb: f64,
    pub gpu: BTreeMap<String, f64>,
    pub at: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Bucket {
    pub windows: VecDeque<Sample>,
    pub at: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cost {
    pub cores: f64,
    pub commit_mb: f64,
    pub gpu: BTreeMap<String, f64>,
    pub n: usize,
    pub confidence: Confidence,
}

pub fn median(mut v: Vec<f64>) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    let half = v.len() / 2;
    Some(*v.select_nth_unstable_by(half, f64::total_cmp).1)
}

impl Bucket {
    fn add(&mut self, s: Sample) {
        self.at = self.at.max(s.at);
        self.windows.push_back(s);
        while self.windows.len() > KEPT_WINDOWS {
            self.windows.pop_front();
        }
    }

    fn cost(&self, now_ms: i64) -> Option<Cost> {
        let w = &self.windows;
        let mut adapters: Vec<&String> = w.iter().flat_map(|s| s.gpu.keys()).collect();
        adapters.sort();
        adapters.dedup();
        let gpu = adapters
            .into_iter()
            .filter_map(|a| Some((a.clone(), median(w.iter().filter_map(|s| s.gpu.get(a).copied()).collect())?)))
            .collect();
        let n = w.iter().filter(|s| now_ms - s.at < FRESH_MS).count();
        Some(Cost {
            cores: median(w.iter().map(|s| s.cores).collect())?,
            commit_mb: median(w.iter().map(|s| s.commit_mb).collect())?,
            gpu,
            n,
            confidence: if n >= MEASURED_FROM { Confidence::Measured } else { Confidence::Estimated },
        })
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Smooth {
    pub minutes: f64,
    pub episodes: u32,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SavedUsual {
    pub avg_ms: f64,
    pub tail_ms: f64,
    pub main_account: i64,
    pub at: i64,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SavedRamp {
    pub n: u32,
    pub limit: RoomLimit,
    pub main_account: i64,
    pub at: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct PowerModel {
    pub usual: Option<SavedUsual>,
    pub buckets: BTreeMap<String, Bucket>,
    pub smooth: BTreeMap<u32, Smooth>,
    pub ramp: Option<SavedRamp>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Fingerprint {
    pub threads: u32,
    pub ram_mb: f64,
    pub gpus: Vec<String>,
}

impl Fingerprint {
    fn same(&self, o: &Fingerprint) -> bool {
        self.threads == o.threads
            && (self.ram_mb - o.ram_mb).abs() <= SAME_RAM * self.ram_mb.max(o.ram_mb)
            && self.gpus == o.gpus
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SavedPick {
    pub fps_cap: Option<u16>,
    pub gpu: Option<Gpu>,
    pub place_id: Option<i64>,
    pub at: i64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lighter {
    pub key: BucketKey,
    pub saving: f64,
    pub more: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Model {
    pub fp: Option<Fingerprint>,
    pub power: BTreeMap<Power, PowerModel>,
    pub launch: BTreeMap<i64, SavedPick>,
    pub hidden: BTreeMap<String, i64>,
}

impl Model {
    pub fn for_pc(self, fp: Fingerprint) -> (Model, bool) {
        match &self.fp {
            Some(was) if !was.same(&fp) => (Model { fp: Some(fp), ..Model::default() }, true),
            _ => (Model { fp: Some(fp), ..self }, false),
        }
    }

    fn of(&self, p: Power) -> Option<&PowerModel> {
        self.power.get(&p)
    }

    pub fn add(&mut self, p: Power, key: &BucketKey, s: Sample) {
        let buckets = &mut self.power.entry(p).or_default().buckets;
        buckets.entry(key.id()).or_default().add(s);
        while buckets.len() > KEPT_BUCKETS {
            let Some(oldest) = buckets.iter().min_by_key(|(_, b)| b.at).map(|(k, _)| k.clone()) else { break };
            buckets.remove(&oldest);
        }
    }

    pub fn cost(&self, p: Power, key: &BucketKey, now_ms: i64) -> Option<Cost> {
        self.of(p)?.buckets.get(&key.id())?.cost(now_ms)
    }

    pub fn nearest(&self, p: Power, key: &BucketKey, now_ms: i64) -> Option<Cost> {
        if let Some(c) = self.cost(p, key, now_ms) {
            return Some(c);
        }
        let buckets = &self.of(p)?.buckets;
        let near = |fps: Option<FpsBucket>, window: Option<Window>| {
            buckets
                .iter()
                .filter(|(id, _)| fps.zip(window).is_none_or(|(f, w)| BucketKey::matches(id, f, w)))
                .max_by_key(|(_, b)| (b.windows.len(), b.at))
                .and_then(|(_, b)| b.cost(now_ms))
        };
        let c = near(Some(key.fps), Some(key.window)).or_else(|| near(None, None))?;
        Some(Cost { confidence: Confidence::Estimated, ..c })
    }

    pub fn preset_cost(&self, p: Power, fps: FpsBucket, window: Window, now_ms: i64) -> Option<(f64, f64)> {
        self.of(p)?
            .buckets
            .iter()
            .filter(|(id, _)| BucketKey::matches(id, fps, window))
            .filter_map(|(_, b)| b.cost(now_ms))
            .filter(|c| c.confidence == Confidence::Measured && c.commit_mb > 0.0 && c.cores > 0.0)
            .max_by_key(|c| c.n)
            .map(|c| (c.commit_mb, c.cores))
    }

    pub fn observe(&mut self, p: Power, n: u32, minutes: f64, episode: bool) {
        let s = self.power.entry(p).or_default().smooth.entry(n).or_default();
        s.minutes += minutes;
        s.episodes += u32::from(episode);
    }

    pub fn smooth_most(&self, p: Power) -> Option<u32> {
        let too_many = self.of(p)?.smooth.iter().find(|(_, s)| {
            s.minutes >= SMOOTH_MINUTES && f64::from(s.episodes) * SMOOTH_MINUTES / s.minutes > SMOOTH_EPISODES
        })?;
        Some(too_many.0.saturating_sub(1))
    }

    pub fn smooth_limit(&self, p: Power, main_account: Option<i64>, now_ms: i64) -> Option<u32> {
        let ramp = self
            .of(p)?
            .ramp
            .filter(|r| {
                r.limit == RoomLimit::Smooth && Some(r.main_account) == main_account && now_ms - r.at < FRESH_MS
            })
            .map(|r| r.n);
        match (self.smooth_most(p), ramp) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    pub fn keep_ramp(&mut self, p: Power, r: SavedRamp) {
        self.power.entry(p).or_default().ramp = Some(r);
    }

    pub fn usual(&self, p: Power, main_account: i64, now_ms: i64) -> Option<SavedUsual> {
        self.of(p)?.usual.filter(|u| u.main_account == main_account && now_ms - u.at < FRESH_MS)
    }

    pub fn keep_usual(&mut self, p: Power, u: SavedUsual) {
        self.power.entry(p).or_default().usual = Some(u);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn lighter(
        &self,
        p: Power,
        now: &BucketKey,
        free_fps: bool,
        free_lane: bool,
        limit: RoomLimit,
        more_now: u32,
        more: impl Fn(&BucketKey, &Cost) -> Option<u32>,
        now_ms: i64,
    ) -> Option<Lighter> {
        let measured = |k: &BucketKey| self.cost(p, k, now_ms).filter(|c| c.confidence == Confidence::Measured);
        let used = |c: &Cost| match limit {
            RoomLimit::Ram => c.commit_mb,
            RoomLimit::Gpu => c.gpu.values().copied().fold(0.0, f64::max),
            RoomLimit::Cpu | RoomLimit::Smooth => c.cores,
        };
        let before = used(&measured(now)?);
        self.of(p)?
            .buckets
            .keys()
            .filter_map(|id| BucketKey::parse(id))
            .filter(|k| k != now && k.window == now.window)
            .filter(|k| (k.fps == now.fps || free_fps) && (k.lane == now.lane || (free_lane && k.lane != Gpu::Auto)))
            .filter_map(|k| {
                let c = measured(&k)?;
                let saving = if before > 0.0 { 1.0 - used(&c) / before } else { 0.0 };
                let more = more(&k, &c).unwrap_or(0);
                (saving >= SAVING || more >= more_now + ROOM_GAIN).then_some(Lighter { key: k, saving, more })
            })
            .max_by(|a, b| a.more.cmp(&b.more).then(a.saving.total_cmp(&b.saving)))
    }

    pub fn hide(&mut self, id: &str, now_ms: i64) {
        self.hidden.retain(|_, until| *until > now_ms);
        self.hidden.insert(id.to_owned(), now_ms + HIDE_MS);
    }

    pub fn hidden(&self, id: &str, now_ms: i64) -> bool {
        self.hidden.get(id).is_some_and(|&until| until > now_ms)
    }
}

pub struct RoomIn {
    pub threads: u32,
    pub other_cores: f64,
    pub main_cores: f64,
    pub alt_cores: f64,
    pub commit_mb: f64,
    pub limit_mb: f64,
    pub avail_mb: f64,
    pub gpu_used: Option<f64>,
    pub gpu_cost: Option<f64>,
    pub smooth_most: Option<u32>,
    pub n: u32,
}

fn fits(spare: f64, per: f64) -> Option<i64> {
    (per > 0.0).then(|| (spare / per).floor().max(0.0) as i64)
}

pub fn room(r: &RoomIn, c: &Cost) -> Option<Room> {
    let cpu = fits(CPU_ROOM * f64::from(r.threads) - r.other_cores - r.main_cores - r.alt_cores, c.cores);
    let commit = fits(COMMIT_ROOM * r.limit_mb - r.commit_mb - COMMIT_SPARE_MB, c.commit_mb);
    let avail = fits(r.avail_mb - AVAIL_SPARE_MB, c.commit_mb);
    let ram = commit.max(avail).filter(|_| r.limit_mb > 0.0);
    let gpu =
        r.gpu_used.zip(r.gpu_cost.filter(|&g| g >= GPU_COUNTS_FROM)).and_then(|(used, per)| fits(GPU_ROOM - used, per));
    let smooth = r.smooth_most.map(|m| (i64::from(m) - i64::from(r.n)).max(0));
    [(cpu, RoomLimit::Cpu), (ram, RoomLimit::Ram), (gpu, RoomLimit::Gpu), (smooth, RoomLimit::Smooth)]
        .into_iter()
        .filter_map(|(n, limit)| Some((n?, limit)))
        .min_by_key(|(n, _)| *n)
        .map(|(n, limit)| Room { more: n.clamp(0, i64::from(u32::MAX)) as u32, limit, confidence: c.confidence })
}

struct Open {
    since: Instant,
    t0: u64,
    ticks: u64,
    key: BucketKey,
    level: u8,
}

#[derive(Default)]
pub struct Steady {
    open: HashMap<String, Open>,
}

impl Steady {
    pub fn feed(
        &mut self,
        id: &str,
        t0: u64,
        ticks: u64,
        key: Option<BucketKey>,
        level: u8,
        now: Instant,
    ) -> Option<f64> {
        let Some(key) = key.filter(|_| level <= 1) else {
            self.open.remove(id);
            return None;
        };
        let fresh = Open { since: now, t0, ticks, key, level };
        let Some(w) = self.open.get_mut(id).filter(|w| (w.t0, w.key, w.level) == (t0, key, level) && ticks >= w.ticks)
        else {
            self.open.insert(id.to_owned(), fresh);
            return None;
        };
        let secs = now.saturating_duration_since(w.since).as_secs_f64();
        if now.saturating_duration_since(w.since) < STEADY_FOR {
            return None;
        }
        let cores = (ticks - w.ticks) as f64 / CORE_TICKS / secs;
        *w = fresh;
        Some(cores)
    }

    pub fn keep(&mut self, running: impl Fn(&str) -> bool) {
        self.open.retain(|id, _| running(id));
    }

    pub fn clear(&mut self) {
        self.open.clear();
    }
}
