use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager, State};

use super::instances::close_for_user;
use super::{notice, now_ms};
use crate::App;
use crate::error::{AppError, Result};

pub(super) fn shutdown_secs(at_ms: Option<i64>, in_secs: Option<u32>, now_ms: i64) -> Result<u32> {
    let secs = match (in_secs, at_ms) {
        (Some(s), _) => i64::from(s),
        (None, Some(at)) => (at - now_ms + 999).div_euclid(1000),
        (None, None) => return Err(AppError::Invalid(tr!("Pick when to shut down."))),
    };
    if !(60..=7 * 24 * 3600).contains(&secs) {
        return Err(AppError::Invalid(tr!("The shutdown must be 1 minute to 7 days from now.")));
    }
    Ok(secs as u32)
}

const SHUTDOWN_KEY: &str = "shutdown_at";

pub fn pending_shutdown(db: &crate::storage::Db) -> Option<i64> {
    pending_deadline(db, SHUTDOWN_KEY)
}

fn pending_deadline(db: &crate::storage::Db, key: &str) -> Option<i64> {
    let v =
        db.setting_value(key).inspect_err(|e| log::warn!("could not read the {key} deadline: {e}")).ok().flatten()?;
    v.parse::<i64>()
        .inspect_err(|e| log::warn!("{key} deadline {v:?} unreadable: {e}"))
        .ok()
        .filter(|&at| at > now_ms())
}

pub(super) const CLOSE_AT_KEY: &str = "close_at";

pub fn pending_close_at(db: &crate::storage::Db) -> Option<i64> {
    pending_deadline(db, CLOSE_AT_KEY)
}

pub(crate) fn close_at_secs(at_ms: Option<i64>, in_secs: Option<u32>, now_ms: i64) -> Result<u32> {
    shutdown_secs(at_ms, in_secs, now_ms)
        .map_err(|_| AppError::Invalid(tr!("Pick a time 1 minute to 7 days from now.")))
}

#[tauri::command]
pub fn close_at_schedule(
    app: AppHandle,
    s: State<'_, App>,
    at_ms: Option<i64>,
    in_secs: Option<u32>,
) -> Result<Option<i64>> {
    let deadline = now_ms() + i64::from(close_at_secs(at_ms, in_secs, now_ms())?) * 1000;
    *s.close_at.lock().unwrap_or_else(|e| e.into_inner()) = Some(deadline);
    if let Err(e) = s.db.set_setting_value(CLOSE_AT_KEY, Some(&deadline.to_string())) {
        log::warn!("the close-at deadline wasn't stored: {e}");
    }
    arm_close_at(&app, deadline);
    Ok(Some(deadline))
}

#[tauri::command]
pub fn close_at_cancel(s: State<'_, App>) -> Result<Option<i64>> {
    *s.close_at.lock().unwrap_or_else(|e| e.into_inner()) = None;
    s.db.set_setting_value(CLOSE_AT_KEY, None)?;
    Ok(None)
}

#[tauri::command]
pub fn close_at_status(s: State<'_, App>) -> Option<i64> {
    *s.close_at.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn arm_close_at(app: &AppHandle, deadline: i64) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(u64::try_from(deadline - now_ms()).unwrap_or(0))).await;
        let s = app.state::<App>();
        {
            let mut at = s.close_at.lock().unwrap_or_else(|e| e.into_inner());
            if *at != Some(deadline) {
                return;
            }
            *at = None;
        }
        if let Err(e) = s.db.set_setting_value(CLOSE_AT_KEY, None) {
            log::warn!("the close-at deadline wasn't cleared: {e}");
        }
        if let Some(p) = s.bulk.current() {
            let _ = s.bulk.cancel(&p.batch_id);
        }
        match close_for_user(&s).await {
            Ok(()) => notice(&app, false, tr!("Every client was closed at the time you set.")),
            Err(e) => notice(&app, true, e.message()),
        }
        let _ = app.emit("app://close-at", ());
    });
}

#[tauri::command(async)]
pub fn shutdown_schedule(
    app: AppHandle,
    s: State<'_, App>,
    at_ms: Option<i64>,
    in_secs: Option<u32>,
    close_clients: bool,
) -> Result<Option<i64>> {
    let secs = shutdown_secs(at_ms, in_secs, now_ms())?;
    let mut at = s.shutdown.lock().unwrap_or_else(|e| e.into_inner());
    if at.take().is_some() {
        let _ = crate::platform::cancel_os_shutdown();
    }
    if let Err(text) = crate::platform::schedule_os_shutdown(secs) {
        return Err(AppError::Invalid(tr!("Windows wouldn't schedule the shutdown: {text}", text = text)));
    }
    let deadline = now_ms() + i64::from(secs) * 1000;
    *at = Some(deadline);
    if let Err(e) = s.db.set_setting_value(SHUTDOWN_KEY, Some(&deadline.to_string())) {
        log::warn!("the shutdown's deadline wasn't stored: {e}");
    }
    log::info!("shutdown scheduled in {secs} s");
    if close_clients {
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_secs(u64::from(secs.saturating_sub(30)))).await;
            let s = app.state::<App>();
            if *s.shutdown.lock().unwrap_or_else(|e| e.into_inner()) == Some(deadline)
                && let Err(e) = close_for_user(&s).await
            {
                log::warn!("could not close the clients before the shutdown: {e}");
            }
        });
    }
    Ok(Some(deadline))
}

#[tauri::command]
pub fn shutdown_cancel(s: State<'_, App>) -> Result<Option<i64>> {
    let mut at = s.shutdown.lock().unwrap_or_else(|e| e.into_inner());
    if at.is_some() {
        if let Err(text) = crate::platform::cancel_os_shutdown() {
            return Err(AppError::Invalid(tr!("Windows wouldn't call off the shutdown: {text}", text = text)));
        }
        log::info!("shutdown called off");
    }
    *at = None;
    s.db.set_setting_value(SHUTDOWN_KEY, None)?;
    Ok(None)
}

#[tauri::command]
pub fn shutdown_status(s: State<'_, App>) -> Option<i64> {
    *s.shutdown.lock().unwrap_or_else(|e| e.into_inner())
}
