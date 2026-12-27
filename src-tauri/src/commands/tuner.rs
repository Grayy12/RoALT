use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter, State};

use super::now_ms;
use super::performance::{BENCHING, performance_specs};
use crate::App;
use crate::error::{AppError, Result};
use crate::instances::tuner;

#[tauri::command(async)]
pub fn tuner_status(s: State<'_, App>) -> Result<crate::instances::tuner::TunerStatus> {
    let load = tuner::load(&s.metrics, s.tuner.mode() != crate::model::TunerMode::Off);
    Ok(s.tuner.status(crate::instances::frames::status(), load))
}

#[tauri::command(async)]
pub fn tuner_log(
    s: State<'_, App>,
    before_id: Option<i64>,
    limit: u32,
) -> Result<Vec<crate::instances::tuner::TunerDecision>> {
    let rows = s.db.tuner_events(before_id, limit.clamp(1, 200))?;
    Ok(rows
        .into_iter()
        .filter_map(|(id, detail)| {
            serde_json::from_str::<tuner::TunerDecision>(&detail).ok().map(|d| tuner::TunerDecision { id, ..d })
        })
        .collect())
}

#[tauri::command(async)]
pub fn tuner_forget(app: AppHandle, s: State<'_, App>) -> Result<()> {
    s.tuner.forget(&s.db, now_ms())?;
    let _ = app.emit("tuner://changed", ());
    let _ = app.emit("tuner://costs", ());
    Ok(())
}

const CHECK_LONGEST: Duration = Duration::from_secs(90);
const CHECK_STOPS: Duration = Duration::from_secs(5);

#[tauri::command]
pub async fn tuner_check(app: AppHandle, s: State<'_, App>) -> Result<()> {
    if BENCHING.load(std::sync::atomic::Ordering::SeqCst) {
        return Err(AppError::Invalid(tr!("A measurement is already running.")));
    }
    let _measuring = s.bulk.begin_measuring()?;
    s.tuner.ask_check().map_err(AppError::Invalid)?;
    let _ = app.emit("tuner://changed", ());
    let until = Instant::now() + CHECK_LONGEST;
    while s.tuner.running() && Instant::now() < until + CHECK_STOPS {
        if Instant::now() > until {
            s.tuner.stop();
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    Ok(())
}

#[tauri::command]
pub async fn tuner_ramp_start(app: AppHandle, plan: crate::instances::tuner::RampPlan) -> Result<()> {
    if BENCHING.load(std::sync::atomic::Ordering::SeqCst) {
        return Err(AppError::Invalid(tr!("A measurement is already running.")));
    }
    let (started, begun) = tokio::sync::oneshot::channel();
    tauri::async_runtime::spawn(tuner::ramp(app, plan, started));
    begun.await.unwrap_or_else(|_| Err(AppError::Invalid(tr!("Find my limit could not start."))))
}

#[tauri::command]
pub fn tuner_stop(s: State<'_, App>) {
    s.tuner.stop();
}

#[tauri::command(async)]
pub fn bench_status(s: State<'_, App>) -> crate::bench::Status {
    crate::bench::run::current(&s)
}

#[tauri::command]
pub async fn bench_start(app: AppHandle, request: crate::bench::Request) -> Result<()> {
    if BENCHING.load(std::sync::atomic::Ordering::SeqCst) {
        return Err(AppError::Invalid(tr!("A measurement is already running.")));
    }
    let (started, begun) = tokio::sync::oneshot::channel();
    tauri::async_runtime::spawn(crate::bench::run::run(app, request, started));
    begun.await.unwrap_or_else(|_| Err(AppError::Invalid(tr!("The benchmark could not start."))))
}

#[tauri::command]
pub fn bench_stop() {
    crate::bench::run::stop();
}

#[tauri::command]
pub async fn bench_delete(app: AppHandle) -> Result<()> {
    crate::bench::run::delete(&app).await
}

#[tauri::command]
pub async fn bench_estimate(app: AppHandle, preset: crate::bench::Preset) -> Result<crate::bench::api::Estimate> {
    let specs = performance_specs(app).await?;
    crate::bench::api::estimate(preset, &specs)
        .await
        .map_err(|_| AppError::Wait(tr!("The benchmark service can't be reached.")))
}

#[tauri::command]
pub async fn tuner_suggestion(
    app: AppHandle,
    s: State<'_, App>,
    id: String,
    choice: crate::instances::tuner::SuggestionChoice,
) -> Result<()> {
    let gone = || AppError::Invalid(tr!("This suggestion is no longer there."));
    let g = s.tuner.suggestion(&id).ok_or_else(gone)?;
    match choice {
        tuner::SuggestionChoice::Dismiss => s.tuner.dismiss(&s, &id, now_ms()),
        tuner::SuggestionChoice::UseNew => {
            let universe = match g.universe_id {
                Some(u) => u,
                None => crate::launcher::universe_of(&s.api, g.place_id).await?.ok_or_else(|| {
                    AppError::Invalid(tr!("Roblox doesn't know this game, so the pick can't be kept."))
                })?,
            };
            let d = s.tuner.use_pick(&s, &g, universe, now_ms())?;
            tuner::keep(&s.db, &d);
        }
    }
    let _ = app.emit("tuner://changed", ());
    Ok(())
}

#[tauri::command(async)]
pub fn tuner_pick_remove(app: AppHandle, s: State<'_, App>, universe_id: i64) -> Result<()> {
    if !s.tuner.remove_pick(&s, universe_id) {
        return Err(AppError::Invalid(tr!("This game has no Tuner pick.")));
    }
    let _ = app.emit("tuner://changed", ());
    Ok(())
}
