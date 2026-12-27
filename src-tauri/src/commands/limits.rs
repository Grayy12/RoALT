use tauri::{AppHandle, Manager, State};

use super::{accounts_changed, blocking, check_limits, instances_changed, now_ms};
use crate::App;
use crate::error::{AppError, Result};
use crate::instances::qos;
use crate::model::*;

#[tauri::command]
pub fn cpu_topology() -> Vec<u8> {
    crate::instances::limits::efficiency_classes()
}

#[tauri::command]
pub async fn instance_set_limits(app: AppHandle, s: State<'_, App>, id: String, limits: Limits) -> Result<()> {
    check_limits(&limits)?;
    let (prev, client) = s.tracker.set_limits(&id, limits).ok_or(AppError::NotFound)?;
    instances_changed(&app);
    let kept = id.clone();
    if client.is_none() {
        remember_client(&app, &s, &kept);
        return Ok(());
    }
    let app2 = app.clone();
    let r = blocking(move || {
        let s = app2.state::<App>();
        let v = s.db.settings().unwrap_or_else(|e| {
            log::warn!("could not read settings for the limits of {id}; using defaults: {e}");
            Default::default()
        });
        let held = s.tracker.throttle(v.mem_throttle.mb, now_ms()).0;
        let plan = crate::instances::limits::plan_now(&s, &v, &s.tracker.clients(), &held).0;
        match plan.into_iter().find(|c| c.0 == id) {
            Some((_, pid, t0, l)) => s.limiter.apply(&id, pid, t0, l).map_err(|e| (id, e)),
            None => Ok(()),
        }
    })
    .await?;
    if let Err((id, e)) = r {
        s.tracker.set_limits(&id, prev);
        instances_changed(&app);
        return Err(e);
    }
    remember_client(&app, &s, &kept);
    Ok(())
}

#[tauri::command]
pub async fn instances_apply_limits(app: AppHandle, s: State<'_, App>, limits: Limits) -> Result<u32> {
    check_limits(&limits)?;
    let ids: Vec<String> =
        s.tracker.list().into_iter().filter(|i| i.state != InstanceState::Exited).map(|i| i.id).collect();
    let mut updated = 0u32;
    for id in &ids {
        if s.tracker.set_limits(id, limits).is_some() {
            updated += 1;
        }
    }
    instances_changed(&app);
    let app2 = app.clone();
    blocking(move || {
        let s = app2.state::<App>();
        let v = s.db.settings().unwrap_or_default();
        let held = s.tracker.throttle(v.mem_throttle.mb, now_ms()).0;
        let plan = crate::instances::limits::plan_now(&s, &v, &s.tracker.clients(), &held).0;
        for (id, pid, t0, l) in plan {
            if let Err(e) = s.limiter.apply(&id, pid, t0, l) {
                log::warn!("bulk limits: could not apply to {id}: {e}");
            }
        }
    })
    .await?;
    Ok(updated)
}

fn remember_client(app: &AppHandle, s: &App, id: &str) {
    let Some(i) = s.tracker.get(id) else { return };
    match s.db.remember_client_prefs(i.account_id, crate::model::ClientPrefs { limits: i.limits, anti_afk: i.anti_afk })
    {
        Ok(()) => accounts_changed(app),
        Err(e) => log::warn!("the limits of account {} aren't remembered: {e}", i.account_id),
    }
}

#[tauri::command]
pub fn instance_set_anti_afk(app: AppHandle, s: State<'_, App>, id: String, enabled: bool) -> Result<()> {
    if !s.tracker.set_anti_afk(&id, enabled) {
        return Err(AppError::NotFound);
    }
    instances_changed(&app);
    remember_client(&app, &s, &id);
    Ok(())
}

#[tauri::command(async)]
pub fn accounts_set_anti_afk(app: AppHandle, s: State<'_, App>, ids: Vec<i64>, enabled: bool) -> Result<()> {
    for &id in &ids {
        let prefs = s.db.effective(id)?.client_limits.unwrap_or_default();
        s.db.remember_client_prefs(id, crate::model::ClientPrefs { anti_afk: enabled, ..prefs })?;
        s.tracker.set_account_anti_afk(id, enabled);
    }
    accounts_changed(&app);
    instances_changed(&app);
    Ok(())
}

#[tauri::command]
pub async fn instance_trim(app: AppHandle, s: State<'_, App>, id: String) -> Result<(u64, u64)> {
    s.tracker.get(&id).ok_or(AppError::NotFound)?;
    let (_, pid, t0, _) = s
        .tracker
        .clients()
        .into_iter()
        .find(|c| c.0 == id)
        .ok_or_else(|| AppError::Invalid(tr!("That client hasn't started yet, or has closed.")))?;
    blocking(move || app.state::<App>().limiter.logged_trim("by hand", pid, t0)).await?
}

const QOS_KEY: &str = "qos:applied";

pub(crate) fn bandwidth(s: &App) -> Result<BandwidthStatus> {
    let kbps = s.db.settings()?.bandwidth_kbps;
    let now = now_ms();
    let boot = qos::boot_ms(now);
    let applied = s.db.cache_get(QOS_KEY, i64::MAX / 2, now)?.is_some_and(|(_, at)| qos::applied_this_boot(at, boot));
    Ok(BandwidthStatus { kbps, active: kbps > 0 && applied })
}

#[tauri::command]
pub fn bandwidth_status(s: State<'_, App>) -> Result<BandwidthStatus> {
    bandwidth(&s)
}

#[tauri::command]
pub async fn bandwidth_apply(s: State<'_, App>, kbps: u32) -> Result<BandwidthStatus> {
    qos::script(kbps)?;
    blocking(move || qos::apply(kbps)).await??;
    {
        let _change = s.db.settings_change();
        let mut v = s.db.settings()?;
        v.bandwidth_kbps = kbps;
        s.db.save_settings(&v)?;
    }
    s.db.cache_put(QOS_KEY, "", qos::boot_ms(now_ms()))?;
    bandwidth(&s)
}
