use tauri::{AppHandle, State};

use super::launching::user_lookup;
use crate::App;
use crate::error::{AppError, Result};
use crate::model::*;

#[tauri::command]
pub fn mcp_exe() -> Result<String> {
    crate::platform::self_exe().map(|p| p.display().to_string()).map_err(|e| AppError::Internal(e.to_string()))
}

#[tauri::command]
pub fn self_update_status(s: State<'_, App>) -> AppUpdate {
    crate::self_update::status(&s)
}

#[tauri::command]
pub async fn news(s: State<'_, App>) -> Result<crate::model::News> {
    if !s.db.settings().is_ok_and(|v| v.news) {
        return Ok(crate::model::News::default());
    }
    Ok(crate::news::fetch().await)
}

#[tauri::command]
pub async fn extras() -> crate::model::Extras {
    crate::news::extras().await
}

#[tauri::command]
pub async fn online_ping(s: State<'_, App>) -> Result<Option<crate::online::Online>> {
    if !s.db.settings().is_ok_and(|v| v.online_count) {
        return Ok(None);
    }
    Ok(crate::online::ping(s.tracker.clients().len()).await)
}

#[tauri::command]
pub async fn self_update_check(app: AppHandle) -> Result<AppUpdate> {
    crate::self_update::check(&app).await
}

#[tauri::command]
pub async fn self_update_install(app: AppHandle) -> Result<()> {
    crate::self_update::install(&app).await
}

#[tauri::command]
pub async fn qa_status(app: AppHandle, check: bool) -> Result<crate::model::QaStatus> {
    crate::qa::status(&app, check).await
}

#[tauri::command]
pub fn qa_sign_in(app: AppHandle) -> Result<()> {
    crate::qa::sign_in(&app)
}

#[tauri::command]
pub async fn qa_code_start(app: AppHandle, s: State<'_, App>, name: String) -> Result<crate::model::QaCode> {
    let user = user_lookup(s, name).await?;
    crate::qa::start_code(&app, user.user_id).await
}

#[tauri::command]
pub async fn qa_code_finish(app: AppHandle) -> Result<()> {
    crate::qa::finish_code(&app).await
}

#[tauri::command]
pub async fn qa_sign_out(app: AppHandle) -> Result<crate::model::QaStatus> {
    crate::qa::sign_out(&app).await
}

#[tauri::command]
pub async fn qa_back_to_stable(app: AppHandle, start_fresh: bool) -> Result<()> {
    crate::qa::back_to_stable(&app, start_fresh).await
}

#[tauri::command]
pub async fn self_verify(online: bool) -> Result<CopyCheck> {
    crate::self_update::verify_copy(online).await
}

#[tauri::command]
pub fn network_ledger() -> Vec<HostUse> {
    crate::http::ledger()
}

#[tauri::command]
pub fn window_to_tray(window: tauri::Window) {
    crate::hide_main(&window);
}

#[tauri::command]
pub fn app_quit(app: AppHandle) {
    app.exit(0);
}

#[tauri::command]
pub fn network_status(s: State<'_, App>) -> NetworkStatus {
    s.network.get()
}

#[tauri::command]
pub fn platform_caps() -> PlatformCaps {
    crate::platform::caps()
}

#[tauri::command]
pub fn macos_permissions() -> MacPermissions {
    crate::platform::macos_permissions()
}

#[tauri::command]
pub fn macos_request_permission(kind: String) -> MacPermissions {
    crate::platform::request_macos_permission(&kind)
}
