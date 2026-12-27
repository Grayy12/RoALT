use std::path::Path;
use std::time::Duration;

use tauri::{AppHandle, Manager, State};

use super::{blocking, check_fps, check_limits, check_window_size, now_ms};
use crate::App;
use crate::error::{AppError, Result};
use crate::instances::frames;
use crate::model::*;

pub fn cores() -> u32 {
    crate::instances::limits::threads_in_every_group()
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get() as u32))
}

#[tauri::command]
pub async fn instances_metrics(app: AppHandle) -> Result<Vec<ClientMetrics>> {
    blocking(move || {
        let s = app.state::<App>();
        let mut out = s.metrics.sample(&s.tracker.clients());
        if out.iter().any(|m| m.fps.is_none()) {
            let now = now_ms();
            let seen = s.tracker.seen(now);
            for m in out.iter_mut().filter(|m| m.fps.is_none()) {
                m.frame_why = seen
                    .iter()
                    .find(|c| c.id == m.instance_id)
                    .and_then(|c| crate::instances::tuner::client_why(c.pid, c.hung, c.loads, c.in_game_at, now));
            }
        }
        out
    })
    .await
}

#[tauri::command]
pub fn frame_timing_status() -> FrameTiming {
    frames::status()
}

#[tauri::command]
pub async fn frame_timing_allow() -> Result<FrameTiming> {
    blocking(frames::allow).await??;
    Ok(frames::status())
}

#[tauri::command]
pub async fn system_usage(app: AppHandle) -> Result<Option<crate::model::SystemUsage>> {
    blocking(move || app.state::<App>().metrics.system()).await
}

#[tauri::command]
pub async fn own_usage(app: AppHandle) -> Result<crate::model::OwnUsage> {
    blocking(move || app.state::<App>().metrics.own()).await
}

#[tauri::command]
pub fn performance_profile(s: State<'_, App>, preview_fps: Option<u32>) -> Result<String> {
    Ok(crate::performance::of(&s.db.settings()?, preview_fps, now_ms()))
}

#[tauri::command]
pub async fn performance_export(s: State<'_, App>, path: String, preview_fps: Option<u32>) -> Result<()> {
    let text = crate::performance::of(&s.db.settings()?, preview_fps, now_ms());
    crate::vault::backup::write_atomic(Path::new(&path), text.as_bytes())
}

#[tauri::command]
pub async fn performance_read(s: State<'_, App>, path: String) -> Result<crate::performance::Profile> {
    let refused = || AppError::Invalid(tr!("This isn't a RoALT performance profile."));
    if std::fs::metadata(&path)?.len() > crate::performance::MAX_BYTES as u64 {
        return Err(refused());
    }
    let text = std::fs::read_to_string(&path).map_err(|_| refused())?;
    crate::performance::parse(&text, &s.db.settings()?)
}

#[tauri::command]
pub fn performance_parse(s: State<'_, App>, text: String) -> Result<crate::performance::Profile> {
    crate::performance::parse(&text, &s.db.settings()?)
}

#[tauri::command(async)]
pub fn game_rules(s: State<'_, App>) -> Result<Vec<GameRule>> {
    let mut rules: Vec<_> = s.db.game_rules()?.into_values().collect();
    rules.sort_by_key(|a| a.name.to_lowercase());
    Ok(rules)
}

#[tauri::command]
pub async fn game_rule_set(
    s: State<'_, App>,
    target: LaunchTarget,
    profile: crate::performance::Profile,
) -> Result<GameRule> {
    let universe_id = match target {
        LaunchTarget::Universe { universe_id } => Some(universe_id),
        LaunchTarget::Place { place_id, .. }
        | LaunchTarget::Server { place_id, .. }
        | LaunchTarget::PrivateLink { place_id, .. }
        | LaunchTarget::PrivateAccess { place_id, .. } => crate::launcher::universe_of(&s.api, place_id).await?,
        _ => return Err(AppError::Invalid(tr!("Pick a game, not a player or a share link."))),
    };
    let gone = || AppError::Invalid(tr!("This game no longer exists."));
    let universe_id = universe_id.ok_or_else(gone)?;
    let name =
        s.api.games(&[universe_id]).await?.into_iter().find(|g| g.universe_id == universe_id).ok_or_else(gone)?.name;
    let profile = crate::performance::per_client(profile);
    crate::performance::check(&profile, &s.db.settings()?)?;
    s.db.set_game_rule(universe_id, &name, &profile)?;
    Ok(GameRule { universe_id, name, profile })
}

#[tauri::command(async)]
pub fn game_rule_remove(s: State<'_, App>, universe_id: i64) -> Result<()> {
    s.db.remove_game_rule(universe_id)
}

pub(super) static BENCHING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
const BENCH_ROUNDS: usize = 8;
const BENCH_GAP: Duration = Duration::from_millis(2500);

#[tauri::command]
pub async fn performance_benchmark(
    app: AppHandle,
    target: Option<u32>,
    preset: Option<String>,
) -> Result<crate::performance::Benchmark> {
    use std::sync::atomic::Ordering;
    if BENCHING.swap(true, Ordering::SeqCst) {
        return Err(AppError::Invalid(tr!("A measurement is already running.")));
    }
    if app.state::<App>().bulk.measuring() {
        BENCHING.store(false, Ordering::SeqCst);
        return Err(AppError::Invalid(crate::launcher::bulk::measuring()));
    }
    let r = blocking(move || benchmark(&app.state::<App>(), target, preset)).await;
    BENCHING.store(false, Ordering::SeqCst);
    r?
}

const MEASURED_KEY: &str = "measured_rooms";

fn measured_rooms(s: &App) -> crate::performance::MeasuredRooms {
    s.db.setting_value(MEASURED_KEY).ok().flatten().and_then(|raw| serde_json::from_str(&raw).ok()).unwrap_or_default()
}

fn save_measured(s: &App, preset: &str, b: &crate::performance::Bench) -> Result<()> {
    let mut rooms: crate::performance::MeasuredRooms =
        s.db.setting_value(MEASURED_KEY)?.and_then(|raw| serde_json::from_str(&raw).ok()).unwrap_or_default();
    rooms.insert(
        preset.to_owned(),
        crate::performance::Measured {
            per_mb: b.per_mb,
            per_cores: b.per_cores,
            at: now_ms(),
            ram_mb: b.ram_mb,
            cores: b.cores,
        },
    );
    let raw = serde_json::to_string(&rooms).map_err(|e| AppError::Internal(e.to_string()))?;
    s.db.set_setting_value(MEASURED_KEY, Some(&raw))
}

fn benchmark(s: &App, target: Option<u32>, preset: Option<String>) -> Result<crate::performance::Benchmark> {
    use crate::performance::{Bench, Benchmark, Caps, LONG_RUN_MS, Round, measured, suggest};
    let no_game = || AppError::Invalid(tr!("Start a client and let it reach a game first."));
    let in_game = || s.tracker.list().into_iter().filter(|i| i.state == InstanceState::InGame).collect::<Vec<_>>();
    if in_game().is_empty() {
        return Err(no_game());
    }
    let full_quality = s.db.full_quality_accounts()?;
    let mut rounds = Vec::new();
    for i in 0..=BENCH_ROUNDS {
        if i > 0 {
            std::thread::sleep(BENCH_GAP);
        }
        let games = in_game();
        let free = s.tracker.free(&full_quality, now_ms());
        let front = crate::instances::process::foreground_pid();
        let all = s.metrics.sample(&s.tracker.clients());
        let system = s.metrics.system();
        let Some(system) = system.filter(|_| i > 0) else { continue };
        rounds.push(Round {
            games: all
                .iter()
                .filter(|m| games.iter().any(|g| g.id == m.instance_id))
                .map(|m| (m.clone(), front != Some(m.pid) && !free.contains(&m.instance_id)))
                .collect(),
            clients_mb: all.iter().map(|m| m.memory_mb).sum(),
            clients_cpu: all.iter().filter_map(|m| m.cpu_pct).sum(),
            system,
        });
    }
    rounds.retain(|r| !r.games.is_empty());
    let last = rounds.last().ok_or_else(no_game)?;
    let list = in_game();
    let cap_of = |id: &str| list.iter().find(|i| i.id == id).and_then(|i| i.applied_limits.cpu_cap);
    let caps = if !s.limiter.uncapped().is_empty() {
        Caps::Refused
    } else if list.iter().any(|i| i.applied_limits.cpu_cap.is_some()) {
        Caps::Works
    } else {
        Caps::Unknown
    };
    let week = now_ms() - 7 * 24 * 3_600_000;
    let crashes: Vec<Crash> = s.db.crashes()?.into_iter().filter(|c| c.at >= week).collect();
    let bench = Bench {
        under_limits: last.games.iter().any(|(m, bg)| *bg && cap_of(&m.instance_id).is_some()),
        caps,
        mem_restarts: crashes.iter().filter(|c| c.kind == CrashKind::Mem).count() as u32,
        long_crashes: crashes
            .iter()
            .filter(|c| matches!(c.kind, CrashKind::Crash | CrashKind::Hang) && c.uptime_ms >= LONG_RUN_MS)
            .count() as u32,
        ..measured(&rounds, cores())
    };
    let advice = suggest(&bench, &s.db.settings()?, target);
    let saved = preset
        .filter(|p| crate::performance::PRESET_IDS.contains(&p.as_str()) && crate::performance::worth_saving(&bench))
        .filter(|p| {
            save_measured(s, p, &bench)
                .inspect_err(|e| log::warn!("could not save the measured room of {p}: {e}"))
                .is_ok()
        });
    Ok(Benchmark { bench, advice, saved })
}

const DISMISSED_KEY: &str = "insights_dismissed";

fn dismissed_insights(s: &App) -> Result<Vec<String>> {
    Ok(s.db.setting_value(DISMISSED_KEY)?.and_then(|raw| serde_json::from_str(&raw).ok()).unwrap_or_default())
}

#[tauri::command(async)]
pub fn performance_insights(s: State<'_, App>) -> Result<Vec<crate::performance::Insight>> {
    let accounts: Vec<_> = s.db.accounts()?.into_iter().map(|a| (a.id, a.group_ids, a.profile)).collect();
    Ok(crate::performance::insights(&s.db.crashes()?, &accounts, &s.db.settings()?, now_ms(), &dismissed_insights(&s)?))
}

#[tauri::command(async)]
pub fn gpu_adapters() -> Vec<crate::model::GpuAdapter> {
    crate::instances::gpu::pair().map(|p| p.to_vec()).unwrap_or_default()
}

#[tauri::command(async)]
pub fn insight_dismiss(s: State<'_, App>, key: String) -> Result<()> {
    if key.is_empty() || key.len() > 64 {
        return Err(AppError::Internal("bad insight key".into()));
    }
    let kept = crate::performance::dismiss(dismissed_insights(&s)?, key);
    let raw = serde_json::to_string(&kept).map_err(|e| AppError::Internal(e.to_string()))?;
    s.db.set_setting_value(DISMISSED_KEY, Some(&raw))
}

#[tauri::command]
pub async fn performance_specs(app: AppHandle) -> Result<crate::performance::Specs> {
    blocking(move || {
        let s = app.state::<App>();
        let brand = crate::platform::cpu_brand();
        let cpu = match crate::instances::limits::cpus().len() {
            0 => brand.trim().to_owned(),
            n => format!("{n} × {}", brand.trim()),
        };
        let threads = cores();
        let all = s.metrics.sample(&s.tracker.clients());
        let system = s.metrics.system().ok_or_else(|| AppError::Internal("memory status unreadable".into()))?;
        let other_mb = (system.mem_used_mb - all.iter().map(|m| m.memory_mb).sum::<f64>()).max(0.0);
        let other_cores =
            system.cpu_pct.map_or(0.0, |c| (c - all.iter().filter_map(|m| m.cpu_pct).sum::<f64>()).max(0.0))
                * f64::from(threads)
                / 100.0;
        let (gpu, vram_mb) = crate::instances::gpu::adapter().map_or((None, 0.0), |(name, mb)| (Some(name), mb));
        let (rooms, source) = crate::performance::spec_rooms(
            system.mem_total_mb,
            other_mb,
            threads,
            other_cores,
            &s.tuner.preset_costs(&s),
            &measured_rooms(&s),
        );
        Ok(crate::performance::Specs {
            cpu,
            threads,
            ram_mb: system.mem_total_mb,
            integrated: gpu.is_some() && crate::performance::integrated(vram_mb),
            gpu,
            vram_mb,
            rooms,
            source,
        })
    })
    .await?
}

pub(crate) fn apply_performance(v: &mut Settings, patch: &SettingsPatch) -> Result<()> {
    if let Some(f) = patch.fps_cap {
        check_fps(f)?;
        v.fps_cap = f;
    }
    if let Some(l) = patch.low_graphics {
        v.low_graphics = l
    }
    if let Some(l) = patch.lighter_rendering {
        v.lighter_rendering = l
    }
    if let Some(r) = patch.render_flags {
        v.render_flags = r
    }
    if let Some(m) = patch.minimize_on_launch {
        v.minimize_on_launch = m
    }
    if let Some(t) = patch.tiny_on_launch {
        v.tiny_on_launch = t
    }
    if patch.micro_width.is_some() || patch.micro_height.is_some() {
        let size = (patch.micro_width.unwrap_or(v.micro_width), patch.micro_height.unwrap_or(v.micro_height));
        check_window_size(size)?;
        (v.micro_width, v.micro_height) = size;
    }
    if let Some(m) = patch.mem_restart_mb {
        if m != 0 && !(512..=65_536).contains(&m) {
            return Err(AppError::Invalid(tr!("The memory limit must be 0 (off) or 512 to 65 536 MB.")));
        }
        v.mem_restart_mb = m;
    }
    if let Some(t) = patch.mem_throttle {
        if t.mb != 0 && !(512..=65_536).contains(&t.mb) {
            return Err(AppError::Invalid(tr!("The memory throttle must be 0 (off) or 512 to 65 536 MB.")));
        }
        if !(1..=100).contains(&t.cpu_cap) {
            return Err(AppError::Invalid(tr!("The throttle's CPU limit must be 1 to 100 %.")));
        }
        v.mem_throttle = t;
    }
    if let Some(p) = patch.mem_pressure_close_pct {
        if p != 0 && !(80..=98).contains(&p) {
            return Err(AppError::Invalid(tr!("The memory limit for closing alts must be off or 80 to 98 %.")));
        }
        v.mem_pressure_close_pct = p;
    }
    if let Some(m) = patch.trim_every_min {
        if m > 24 * 60 {
            return Err(AppError::Invalid(tr!("Trimming can be at most once a day apart.")));
        }
        v.trim_every_min = m;
    }
    if let Some(a) = patch.auto_spread {
        v.auto_spread = a
    }
    if let Some(f) = patch.fair_cap {
        v.fair_cap = f
    }
    if let Some(x) = patch.load_shield {
        v.load_shield = x
    }
    if let Some(x) = patch.tuner {
        v.tuner = x
    }
    if let Some(x) = patch.frame_timing {
        v.frame_timing = x
    }
    if let Some(x) = patch.gpu {
        v.gpu = x
    }
    if let Some(a) = patch.adaptive {
        check_limits(&a.background)?;
        v.adaptive = a;
    }
    Ok(())
}
