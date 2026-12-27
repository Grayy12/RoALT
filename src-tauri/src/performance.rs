#[cfg(test)]
mod tests;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::error::{AppError, Result};
use crate::model::{
    Adaptive, Gpu, Limits, MemThrottle, Msaa, RenderFlags, Settings, SettingsPatch, TextureQuality, WindowLayout,
};

const FORMAT: &str = "roalt-performance";
const VERSION: u32 = 1;
pub const MAX_BYTES: usize = 64 * 1024;
const PREVIEW_FPS: [u32; 6] = [0, 1, 5, 15, 30, 60];
const SETTINGS_CODE: &str = "LAB1-";

#[derive(Serialize, Deserialize, TS, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct Profile {
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fps_cap: Option<u32>,
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub low_graphics: Option<bool>,
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lighter_rendering: Option<bool>,
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub render_flags: Option<RenderFlags>,
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minimize_on_launch: Option<bool>,
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mute_on_launch: Option<bool>,
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub micro_width: Option<u32>,
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub micro_height: Option<u32>,
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tiny_on_launch: Option<bool>,
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mem_restart_mb: Option<u32>,
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mem_throttle: Option<MemThrottle>,
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trim_every_min: Option<u32>,
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_spread: Option<bool>,
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fair_cap: Option<bool>,
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub adaptive: Option<Adaptive>,
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpu: Option<Gpu>,
    #[ts(optional)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview_fps: Option<u32>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct File {
    format: String,
    version: u32,
    #[serde(default)]
    exported_at: i64,
    #[serde(default)]
    settings: Profile,
}

fn not_a_profile() -> AppError {
    AppError::Invalid(tr!("This isn't a RoALT performance profile."))
}

pub fn of(v: &Settings, preview_fps: Option<u32>, now_ms: i64) -> String {
    let settings = Profile {
        fps_cap: Some(v.fps_cap),
        low_graphics: Some(v.low_graphics),
        lighter_rendering: Some(v.lighter_rendering),
        render_flags: Some(v.render_flags),
        minimize_on_launch: Some(v.minimize_on_launch),
        mute_on_launch: Some(v.mute_on_launch),
        micro_width: Some(v.micro_width),
        micro_height: Some(v.micro_height),
        tiny_on_launch: Some(v.tiny_on_launch),
        mem_restart_mb: Some(v.mem_restart_mb),
        mem_throttle: Some(v.mem_throttle),
        trim_every_min: Some(v.trim_every_min),
        auto_spread: Some(v.auto_spread),
        fair_cap: Some(v.fair_cap),
        adaptive: Some(without_cores(v.adaptive)),
        gpu: Some(v.gpu),
        preview_fps: preview_fps.filter(|f| PREVIEW_FPS.contains(f)),
    };
    let file = File { format: FORMAT.into(), version: VERSION, exported_at: now_ms, settings };
    serde_json::to_string_pretty(&file).expect("plain data serializes")
}

fn without_cores(mut a: Adaptive) -> Adaptive {
    a.background.affinity = None;
    a
}

pub(crate) fn patch_of(p: &Profile) -> SettingsPatch {
    SettingsPatch {
        fps_cap: p.fps_cap,
        low_graphics: p.low_graphics,
        lighter_rendering: p.lighter_rendering,
        render_flags: p.render_flags,
        minimize_on_launch: p.minimize_on_launch,
        mute_on_launch: p.mute_on_launch,
        micro_width: p.micro_width,
        micro_height: p.micro_height,
        tiny_on_launch: p.tiny_on_launch,
        mem_restart_mb: p.mem_restart_mb,
        mem_throttle: p.mem_throttle,
        trim_every_min: p.trim_every_min,
        auto_spread: p.auto_spread,
        fair_cap: p.fair_cap,
        adaptive: p.adaptive,
        gpu: p.gpu,
        ..Default::default()
    }
}

pub fn per_client(p: Profile) -> Profile {
    Profile { mem_throttle: None, trim_every_min: None, auto_spread: None, fair_cap: None, preview_fps: None, ..p }
}

pub fn overlay<'a>(v: &'a Settings, p: Option<&Profile>) -> std::borrow::Cow<'a, Settings> {
    let Some(p) = p else { return std::borrow::Cow::Borrowed(v) };
    let mut v = v.clone();
    macro_rules! over {
        ($($f:ident),*) => { $(if let Some(x) = p.$f { v.$f = x; })* };
    }
    over!(
        fps_cap,
        low_graphics,
        lighter_rendering,
        render_flags,
        minimize_on_launch,
        mute_on_launch,
        micro_width,
        micro_height,
        tiny_on_launch,
        mem_restart_mb,
        adaptive,
        gpu
    );
    std::borrow::Cow::Owned(v)
}

pub fn layered<'a>(v: &'a Settings, rule: Option<&Profile>, own: Option<&Profile>) -> std::borrow::Cow<'a, Settings> {
    match overlay(v, rule) {
        std::borrow::Cow::Borrowed(v) => overlay(v, own),
        std::borrow::Cow::Owned(r) => std::borrow::Cow::Owned(overlay(&r, own).into_owned()),
    }
}

pub fn mute_for(v: &Settings, rule: Option<&Profile>, group: Option<bool>, own: Option<&Profile>, main: bool) -> bool {
    let set = |p: Option<&Profile>| p.and_then(|p| p.mute_on_launch);
    set(own).or(group).unwrap_or_else(|| !main && set(rule).unwrap_or(v.mute_on_launch))
}

fn file_of(text: &str) -> Result<File> {
    let Some(code) = text.trim().strip_prefix(SETTINGS_CODE) else {
        return serde_json::from_str(text).map_err(|_| not_a_profile());
    };
    let json = URL_SAFE_NO_PAD.decode(code).ok().filter(|j| j.first() == Some(&b'{')).ok_or_else(not_a_profile)?;
    let settings = serde_json::from_slice(&json).map_err(|_| not_a_profile())?;
    Ok(File { format: FORMAT.into(), version: VERSION, exported_at: 0, settings })
}

pub fn parse(text: &str, current: &Settings) -> Result<Profile> {
    if text.len() > MAX_BYTES {
        return Err(not_a_profile());
    }
    let file = file_of(text.trim_start_matches('\u{feff}'))?;
    if file.format != FORMAT {
        return Err(not_a_profile());
    }
    if file.version > VERSION {
        return Err(AppError::Invalid(tr!("This profile was made by a newer RoALT; update RoALT first.")));
    }
    let mut p = file.settings;
    p.adaptive = p.adaptive.map(without_cores);
    check(&p, current)?;
    p.preview_fps = p.preview_fps.filter(|f| PREVIEW_FPS.contains(f));
    Ok(p)
}

fn applied(p: &Profile, current: &Settings) -> Result<Settings> {
    let mut v = current.clone();
    crate::commands::performance::apply_performance(&mut v, &patch_of(p))?;
    if let Some(m) = p.mute_on_launch {
        v.mute_on_launch = m;
    }
    Ok(v)
}

pub fn check(p: &Profile, current: &Settings) -> Result<()> {
    applied(p, current).map(drop)
}

const LIGHT_BELOW: f64 = 0.60;
const TIGHT_BELOW: f64 = 0.85;
const FPS_STEPS: [u32; 4] = [60, 30, 20, 10];
const GPU_BUSY: f64 = 80.0;
const GPU_LOW_GRAPHICS: f64 = 50.0;
const MINIMIZE_FROM: u32 = 4;
const MUTE_FROM: u32 = 3;
const TINY: (u32, u32) = (240, 180);
const BG_CAP: (u8, u8) = (25, 10);
const THROTTLE_CAP: u8 = 10;
const THROTTLE_X: f64 = 1.5;
const RESTART_X: f64 = 2.0;
const RESTART_MIN_MB: f64 = 2048.0;
const THROTTLE_UNDER_RESTART: f64 = 0.75;
pub const LONG_RUN_MS: i64 = 2 * 3_600_000;
const LONG_CRASHES: u32 = 2;

#[derive(Serialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Tier {
    Light,
    Tight,
    Over,
}

#[derive(Serialize, TS, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Caps {
    Works,
    Refused,
    #[default]
    Unknown,
}

#[derive(Serialize, TS, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Bench {
    pub cores: u32,
    pub ram_mb: f64,
    pub clients: u32,
    pub background: u32,
    pub per_mb: f64,
    pub peak_private_mb: f64,
    pub per_cores: f64,
    pub free_cores: f64,
    pub under_limits: bool,
    pub other_mb: f64,
    pub other_cores: f64,
    pub gpu_peak: Option<f64>,
    pub caps: Caps,
    pub mem_restarts: u32,
    pub long_crashes: u32,
}

#[derive(Serialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum SuggestionId {
    FpsCap,
    LowGraphics,
    LighterRendering,
    MinimizeOnLaunch,
    TinyOnLaunch,
    MuteOnLaunch,
    AutoSpread,
    FairCap,
    Adaptive,
    TrimEveryMin,
    MemThrottle,
    MemRestart,
    PreviewFps,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Suggestion {
    pub id: SuggestionId,
    pub params: std::collections::BTreeMap<String, f64>,
    pub profile: Profile,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Advice {
    pub n: u32,
    pub tier: Tier,
    pub ram_ratio: f64,
    pub cpu_ratio: f64,
    pub room: Option<u32>,
    pub suggestions: Vec<Suggestion>,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Benchmark {
    pub bench: Bench,
    pub advice: Advice,
    pub saved: Option<String>,
}

pub struct Round {
    pub games: Vec<(crate::model::ClientMetrics, bool)>,
    pub clients_mb: f64,
    pub clients_cpu: f64,
    pub system: crate::model::SystemUsage,
}

pub fn measured(rounds: &[Round], cores: u32) -> Bench {
    let cores = cores.max(1);
    let mean = |v: Vec<f64>| if v.is_empty() { 0.0 } else { v.iter().sum::<f64>() / v.len() as f64 };
    let games = || rounds.iter().flat_map(|r| &r.games);
    let background: Vec<f64> = games().filter(|g| g.1).filter_map(|g| g.0.cpu_pct).collect();
    let free = if background.is_empty() {
        0.0
    } else {
        mean(rounds.iter().map(|r| r.games.iter().filter(|g| !g.1).filter_map(|g| g.0.cpu_pct).sum()).collect())
    };
    let cpu = if background.is_empty() { games().filter_map(|g| g.0.cpu_pct).collect() } else { background };
    let last = rounds.last();
    Bench {
        cores,
        ram_mb: last.map_or(0.0, |r| r.system.mem_total_mb),
        clients: last.map_or(0, |r| r.games.len() as u32),
        background: last.map_or(0, |r| r.games.iter().filter(|g| g.1).count() as u32),
        per_mb: mean(games().map(|g| g.0.memory_mb).collect()),
        peak_private_mb: games().map(|g| g.0.private_mb).fold(0.0, f64::max),
        per_cores: mean(cpu) * f64::from(cores) / 100.0,
        free_cores: free * f64::from(cores) / 100.0,
        other_mb: mean(rounds.iter().map(|r| (r.system.mem_used_mb - r.clients_mb).max(0.0)).collect()),
        other_cores: mean(
            rounds.iter().filter_map(|r| r.system.cpu_pct.map(|c| (c - r.clients_cpu).max(0.0))).collect(),
        ) * f64::from(cores)
            / 100.0,
        gpu_peak: rounds
            .iter()
            .filter_map(|r| r.games.iter().filter_map(|g| g.0.gpu_pct).reduce(|a, b| a + b))
            .reduce(f64::max)
            .map(|g| g.min(100.0)),
        ..Bench::default()
    }
}

fn fit(all: f64, other: f64, per: f64, fixed: u32) -> u32 {
    (((TIGHT_BELOW * all - other) / per).floor() + f64::from(fixed)).max(0.0) as u32
}

const PER_CLIENT_MAX_ALTS: (f64, f64) = (600.0, 0.10);
const PER_CLIENT_BALANCED: (f64, f64) = (900.0, 0.30);
const PER_CLIENT_DEFAULTS: (f64, f64) = (1400.0, 0.90);
const INTEGRATED_BELOW_MB: f64 = 512.0;

pub fn guess_per_client(fps_cap: Option<u16>) -> (f64, f64) {
    match fps_cap {
        Some(0..=10) => PER_CLIENT_MAX_ALTS,
        Some(11..=30) => PER_CLIENT_BALANCED,
        _ => PER_CLIENT_DEFAULTS,
    }
}

#[derive(Serialize, TS, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PresetRooms {
    pub max_alts: u32,
    pub balanced: u32,
    pub defaults: u32,
}

#[derive(Serialize, TS, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum RoomSource {
    Tuner,
    Bench,
    #[default]
    Guess,
}

#[derive(Serialize, TS, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PresetSources {
    pub max_alts: RoomSource,
    pub balanced: RoomSource,
    pub defaults: RoomSource,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Specs {
    pub cpu: String,
    pub threads: u32,
    pub ram_mb: f64,
    pub gpu: Option<String>,
    pub vram_mb: f64,
    pub integrated: bool,
    pub rooms: PresetRooms,
    pub source: PresetSources,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Measured {
    pub per_mb: f64,
    pub per_cores: f64,
    pub at: i64,
    pub ram_mb: f64,
    pub cores: u32,
}

pub type MeasuredRooms = std::collections::BTreeMap<String, Measured>;

pub const PRESET_IDS: [&str; 3] = ["maxAlts", "balanced", "defaults"];

pub fn worth_saving(b: &Bench) -> bool {
    b.clients >= 2 && b.per_mb > 0.0 && b.per_cores > 0.0
}

fn fits_pc(m: &Measured, ram_mb: f64, cores: u32) -> bool {
    m.cores == cores && (m.ram_mb - ram_mb).abs() <= 0.02 * ram_mb && m.per_mb > 0.0 && m.per_cores > 0.0
}

pub fn spec_rooms(
    ram_mb: f64,
    other_mb: f64,
    cores: u32,
    other_cores: f64,
    tuner: &[Option<(f64, f64)>; 3],
    measured: &MeasuredRooms,
) -> (PresetRooms, PresetSources) {
    let threads = cores;
    let cores = f64::from(cores.max(1));
    let room = |i: usize, guess: (f64, f64)| {
        let bench =
            measured.get(PRESET_IDS[i]).filter(|m| fits_pc(m, ram_mb, threads)).map(|m| (m.per_mb, m.per_cores));
        let (source, (mb, per_cores)) = match (tuner[i], bench) {
            (Some(t), _) => (RoomSource::Tuner, t),
            (None, Some(b)) => (RoomSource::Bench, b),
            (None, None) => (RoomSource::Guess, guess),
        };
        (fit(ram_mb, other_mb, mb, 0).min(fit(cores, other_cores, per_cores, 0)), source)
    };
    let guesses = [PER_CLIENT_MAX_ALTS, PER_CLIENT_BALANCED, PER_CLIENT_DEFAULTS];
    let [(max_alts, a), (balanced, b), (defaults, d)] = std::array::from_fn(|i| room(i, guesses[i]));
    (PresetRooms { max_alts, balanced, defaults }, PresetSources { max_alts: a, balanced: b, defaults: d })
}

pub fn integrated(vram_mb: f64) -> bool {
    vram_mb < INTEGRATED_BELOW_MB
}

fn mem_limit(mb: f64) -> u32 {
    ((mb / 256.0).ceil() * 256.0).clamp(512.0, 65_536.0) as u32
}

pub fn suggest(b: &Bench, v: &Settings, target: Option<u32>) -> Advice {
    use crate::instances::limits::{fair_cap, spread};
    let n = target.unwrap_or(b.clients).max(1);
    let (nf, cores) = (f64::from(n), f64::from(b.cores.max(1)));
    let free = if b.free_cores > 0.0 { b.clients.saturating_sub(b.background) } else { 0 };
    let ram_ratio = (nf * b.per_mb + b.other_mb) / b.ram_mb.max(1.0);
    let kept = free.min(n);
    let free_share = if free > 0 { b.free_cores * f64::from(kept) / f64::from(free) } else { 0.0 };
    let cpu_ratio = (free_share + f64::from(n - kept) * b.per_cores + b.other_cores) / cores;
    let worst = ram_ratio.max(cpu_ratio);
    let tier = if worst < LIGHT_BELOW {
        Tier::Light
    } else if worst < TIGHT_BELOW {
        Tier::Tight
    } else {
        Tier::Over
    };
    let room = [(b.ram_mb, b.other_mb, b.per_mb, 0), (cores, b.other_cores + b.free_cores, b.per_cores, free)]
        .into_iter()
        .filter(|&(_, _, per, _)| per > 0.0)
        .map(|(all, other, per, fixed)| fit(all, other, per, fixed))
        .min();
    let busy = tier != Tier::Light;
    let over = tier == Tier::Over;
    let gpu = b.gpu_peak.unwrap_or(0.0);

    let mut out = Vec::new();
    let mut add = |id, params: &[(&str, f64)], profile: Profile| match applied(&profile, v) {
        Ok(after) if after != *v || profile.preview_fps.is_some() => {
            out.push(Suggestion { id, params: params.iter().map(|&(k, x)| (k.to_owned(), x)).collect(), profile })
        }
        Ok(_) => {}
        Err(e) => log::warn!("benchmark: dropped suggestion {id:?}: {e}"),
    };

    let step = match tier {
        Tier::Light if n <= 2 => 0,
        Tier::Light => 1,
        Tier::Tight => 2,
        Tier::Over => 3,
    };
    let gpu_busy = gpu >= GPU_BUSY;
    let fps = FPS_STEPS[(step + usize::from(gpu_busy)).min(FPS_STEPS.len() - 1)];
    let fps = if v.fps_cap == 0 { fps } else { v.fps_cap.min(fps) };
    let gpu_param: &[(&str, f64)] = if gpu_busy { &[("gpu", gpu)] } else { &[] };
    add(
        SuggestionId::FpsCap,
        &[&[("fps", f64::from(fps))], gpu_param].concat(),
        Profile { fps_cap: Some(fps), ..Profile::default() },
    );
    if busy || gpu >= GPU_LOW_GRAPHICS {
        let why: &[(&str, f64)] = if busy { &[] } else { &[("gpu", gpu)] };
        add(SuggestionId::LowGraphics, why, Profile { low_graphics: Some(true), ..Profile::default() });
    }
    if busy {
        let mut f = RenderFlags {
            msaa: Msaa::X1,
            texture: TextureQuality::Lowest,
            no_grass: true,
            lowest_frm: true,
            ..v.render_flags
        };
        if over {
            (f.gray_sky, f.pause_voxelizer) = (true, true);
        }
        add(
            SuggestionId::LighterRendering,
            &[],
            Profile { lighter_rendering: Some(true), render_flags: Some(f), ..Profile::default() },
        );
    }
    if over || (busy && n >= MINIMIZE_FROM) {
        add(
            SuggestionId::MinimizeOnLaunch,
            &[("n", nf)],
            Profile { minimize_on_launch: Some(true), ..Profile::default() },
        );
    }
    if over && v.window_layout == WindowLayout::Off {
        let (w, h) = (v.micro_width.min(TINY.0), v.micro_height.min(TINY.1));
        let p =
            Profile { tiny_on_launch: Some(true), micro_width: Some(w), micro_height: Some(h), ..Profile::default() };
        add(SuggestionId::TinyOnLaunch, &[("width", f64::from(w)), ("height", f64::from(h))], p);
    }
    if busy && n >= MUTE_FROM {
        add(SuggestionId::MuteOnLaunch, &[("n", nf)], Profile { mute_on_launch: Some(true), ..Profile::default() });
    }
    if n >= 2 && (spread(0, n, b.cores).is_some() || b.caps == Caps::Refused) {
        add(
            SuggestionId::AutoSpread,
            &[("n", nf), ("cores", cores)],
            Profile { auto_spread: Some(true), ..Profile::default() },
        );
    }
    if n >= 2 && b.caps != Caps::Refused && cpu_ratio >= TIGHT_BELOW {
        add(
            SuggestionId::FairCap,
            &[("cap", f64::from(fair_cap(n, b.cores))), ("n", nf)],
            Profile { fair_cap: Some(true), ..Profile::default() },
        );
    }
    if n >= 2 && busy {
        let bg = v.adaptive.background;
        let cap = if over { BG_CAP.1 } else { BG_CAP.0 };
        let cpu_cap = match b.caps {
            Caps::Refused => bg.cpu_cap.filter(|_| v.adaptive.enabled),
            _ => Some(bg.cpu_cap.map_or(cap, |c| c.min(cap))),
        };
        let a = Adaptive { enabled: true, background: Limits { cpu_cap, eco: true, ..bg } };
        let params: &[(&str, f64)] =
            if b.caps == Caps::Refused { &[] } else { &[("cap", f64::from(cpu_cap.unwrap_or(cap)))] };
        add(SuggestionId::Adaptive, params, Profile { adaptive: Some(a), ..Profile::default() });
    }
    let ram_tight = ram_ratio >= TIGHT_BELOW || b.mem_restarts > 0;
    let trim = if ram_tight {
        Some(15)
    } else if ram_ratio >= LIGHT_BELOW {
        Some(30)
    } else {
        None
    };
    if let Some(t) = trim {
        let t = if v.trim_every_min == 0 { t } else { v.trim_every_min.min(t) };
        add(
            SuggestionId::TrimEveryMin,
            &[("min", f64::from(t))],
            Profile { trim_every_min: Some(t), ..Profile::default() },
        );
    }
    let mut throttle = v.mem_throttle.mb;
    if ram_tight && v.mem_throttle.mb == 0 && b.caps != Caps::Refused {
        let mut mb = mem_limit(b.peak_private_mb * THROTTLE_X);
        if v.mem_restart_mb > 0 {
            mb = mb.min(((f64::from(v.mem_restart_mb) * THROTTLE_UNDER_RESTART / 256.0).floor() * 256.0) as u32);
        }
        if mb >= 512 {
            throttle = mb;
            let t = MemThrottle { mb, cpu_cap: v.mem_throttle.cpu_cap.min(THROTTLE_CAP) };
            add(
                SuggestionId::MemThrottle,
                &[("mb", f64::from(mb)), ("peak", b.peak_private_mb)],
                Profile { mem_throttle: Some(t), ..Profile::default() },
            );
        }
    }
    let crashed = b.long_crashes >= LONG_CRASHES;
    if (ram_ratio >= 1.0 || crashed) && v.mem_restart_mb == 0 {
        let mb = mem_limit((b.peak_private_mb * RESTART_X).max(RESTART_MIN_MB).max(f64::from(throttle) + 512.0));
        let why: &[(&str, f64)] = if crashed { &[("crashes", f64::from(b.long_crashes))] } else { &[] };
        add(
            SuggestionId::MemRestart,
            &[&[("mb", f64::from(mb))], why].concat(),
            Profile { mem_restart_mb: Some(mb), ..Profile::default() },
        );
    }
    if busy {
        let fps = if over { 0 } else { 5 };
        add(
            SuggestionId::PreviewFps,
            &[("fps", f64::from(fps))],
            Profile { preview_fps: Some(fps), ..Profile::default() },
        );
    }
    Advice { n, tier, ram_ratio, cpu_ratio, room, suggestions: out }
}

const ADMIT_BELOW: f64 = 0.90;
const FALLBACK_CLIENT_MB: f64 = 1500.0;

pub fn client_cost(private_mb: &[f64]) -> f64 {
    if private_mb.is_empty() { FALLBACK_CLIENT_MB } else { private_mb.iter().sum::<f64>() / private_mb.len() as f64 }
}

pub fn room_for_one(p: &crate::instances::metrics::Pressure, cost_mb: f64) -> bool {
    let (commit, limit, avail) = (p.commit_mb as f64, p.limit_mb as f64, p.avail_mb as f64);
    !(limit > 0.0 && commit + cost_mb > ADMIT_BELOW * limit && avail < cost_mb)
}

const INSIGHT_WINDOW_MS: i64 = 7 * 24 * 3_600_000;
const GAME_KICK: u32 = 267;
const KICKS_FOR_INSIGHT: usize = 2;
const MEM_RESTARTS_FOR_INSIGHT: usize = 3;

#[derive(Serialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum InsightId {
    IdleKick,
    GroupMemory,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Insight {
    pub id: InsightId,
    pub key: String,
    pub params: std::collections::BTreeMap<String, f64>,
    pub place_id: Option<i64>,
    pub group_id: Option<i64>,
    pub anti_afk: Option<crate::model::AntiAfk>,
    pub profile: Option<Profile>,
    pub account_ids: Vec<i64>,
}

fn lighter_fix(v: &Settings) -> Profile {
    let render_flags = RenderFlags { texture: TextureQuality::Lowest, ..v.render_flags };
    Profile {
        low_graphics: Some(true),
        lighter_rendering: Some(true),
        render_flags: Some(render_flags),
        ..Profile::default()
    }
}

fn has_fix(own: Option<&Profile>, v: &Settings) -> bool {
    own.and_then(|p| p.low_graphics).unwrap_or(v.low_graphics)
        && own.and_then(|p| p.lighter_rendering).unwrap_or(v.lighter_rendering)
        && own.and_then(|p| p.render_flags).unwrap_or(v.render_flags).texture == TextureQuality::Lowest
}

pub fn insights(
    crashes: &[crate::model::Crash],
    accounts: &[(i64, Vec<i64>, Option<Profile>)],
    v: &Settings,
    now: i64,
    dismissed: &[String],
) -> Vec<Insight> {
    use std::collections::BTreeMap;
    let recent: Vec<_> = crashes.iter().filter(|c| c.at >= now - INSIGHT_WINDOW_MS).collect();
    let mut out = Vec::new();

    let mut kicks: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    for c in &recent {
        if let Some(place) = c.place_id
            && c.reason.as_deref().and_then(crate::instances::reasons::code_of) == Some(GAME_KICK)
        {
            kicks.entry(place).or_default().push(c.uptime_ms);
        }
    }
    for (place, mut ups) in kicks.into_iter().filter(|(_, u)| u.len() >= KICKS_FOR_INSIGHT) {
        ups.sort_unstable();
        let mid = ups.len() / 2;
        let median_ms = if ups.len() % 2 == 0 { (ups[mid - 1] + ups[mid]) as f64 / 2.0 } else { ups[mid] as f64 };
        let minutes = median_ms / 60_000.0;
        let a = v.anti_afk;
        if a.enabled && f64::from(a.interval_min) < minutes {
            continue;
        }
        let interval_min = (minutes - 2.0).round().clamp(1.0, 19.0) as u32;
        let fix = crate::model::AntiAfk { enabled: true, interval_min };
        if fix == a {
            continue;
        }
        out.push(Insight {
            id: InsightId::IdleKick,
            key: format!("idleKick:{place}"),
            params: BTreeMap::from([("n".to_owned(), ups.len() as f64), ("minutes".to_owned(), minutes)]),
            place_id: Some(place),
            group_id: None,
            anti_afk: Some(fix),
            profile: None,
            account_ids: Vec::new(),
        });
    }

    let fix = lighter_fix(v);
    let mut groups: BTreeMap<i64, usize> = BTreeMap::new();
    for c in recent.iter().filter(|c| c.kind == crate::model::CrashKind::Mem) {
        for (_, ids, _) in accounts.iter().filter(|(id, _, _)| *id == c.account_id) {
            for g in ids {
                *groups.entry(*g).or_default() += 1;
            }
        }
    }
    for (group, n) in groups.into_iter().filter(|&(_, n)| n >= MEM_RESTARTS_FOR_INSIGHT) {
        let members: Vec<_> = accounts.iter().filter(|(_, ids, _)| ids.contains(&group)).collect();
        if members.iter().all(|(_, _, own)| has_fix(own.as_ref(), v)) {
            continue;
        }
        out.push(Insight {
            id: InsightId::GroupMemory,
            key: format!("groupMem:{group}"),
            params: BTreeMap::from([("n".to_owned(), n as f64)]),
            place_id: None,
            group_id: Some(group),
            anti_afk: None,
            profile: Some(fix.clone()),
            account_ids: members.iter().map(|(id, _, _)| *id).collect(),
        });
    }

    out.retain(|i| !dismissed.contains(&i.key));
    out
}

const MAX_DISMISSED: usize = 100;

pub fn dismiss(mut dismissed: Vec<String>, key: String) -> Vec<String> {
    dismissed.retain(|k| *k != key);
    dismissed.push(key);
    let extra = dismissed.len().saturating_sub(MAX_DISMISSED);
    dismissed.drain(..extra);
    dismissed
}
