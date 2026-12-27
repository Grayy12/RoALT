use tauri::AppHandle;

use crate::error::Result;
use crate::model::*;
use crate::remote::plus;

#[tauri::command(async)]
pub fn remote_status(app: AppHandle) -> Result<RemoteStatus> {
    crate::remote::status(&app)
}

#[tauri::command(async)]
pub fn remote_pair_start(app: AppHandle) -> Result<RemotePairSession> {
    crate::remote::pair_start(&app)
}

#[tauri::command]
pub fn remote_pair_cancel(app: AppHandle) {
    crate::remote::pair_cancel(&app);
}

#[tauri::command(async)]
pub fn remote_pair_approve(
    app: AppHandle,
    viewer_id: String,
    approve: bool,
    role: Option<RemoteRole>,
    groups: Option<Vec<i64>>,
    sas: Option<String>,
) -> Result<()> {
    crate::remote::pair_approve(&app, &viewer_id, approve, role.unwrap_or(RemoteRole::Readonly), groups, sas.as_deref())
}

#[tauri::command(async)]
pub fn remote_device_revoke(app: AppHandle, device_id: String) -> Result<()> {
    crate::remote::device_revoke(&app, &device_id)
}

#[tauri::command(async)]
pub fn remote_device_update(
    app: AppHandle,
    device_id: String,
    label: Option<String>,
    role: Option<RemoteRole>,
) -> Result<()> {
    crate::remote::device_update(&app, &device_id, label, role)
}

#[tauri::command(async)]
pub fn remote_device_scope(app: AppHandle, device_id: String, groups: Option<Vec<i64>>) -> Result<()> {
    crate::remote::device_scope(&app, &device_id, groups)
}

#[tauri::command(async)]
pub fn remote_schedule_cancel(app: AppHandle, id: i64) -> Result<()> {
    crate::remote::schedule::cancel(&app, id)
}

#[tauri::command(async)]
pub fn remote_set_paused(app: AppHandle, paused: bool) -> Result<()> {
    crate::remote::set_paused(&app, paused)
}

#[tauri::command(async)]
pub fn remote_push_test(app: AppHandle, device_id: String) -> Result<()> {
    crate::remote::webpush::test(&app, &device_id)
}

#[tauri::command]
pub async fn remote_plus_buy(app: AppHandle) -> Result<()> {
    plus::buy(&app).await
}

#[tauri::command]
pub async fn remote_plus_enter(app: AppHandle, key: String) -> Result<()> {
    plus::enter(&app, &key).await
}

#[tauri::command(async)]
pub fn remote_plus_key(app: AppHandle) -> Result<String> {
    plus::show(&app)
}

#[tauri::command]
pub async fn remote_plus_refresh(app: AppHandle) -> Result<()> {
    plus::refresh(&app).await
}

#[tauri::command]
pub async fn remote_plus_billing(app: AppHandle) -> Result<()> {
    plus::billing(&app).await
}

#[tauri::command]
pub async fn remote_plus_release(app: AppHandle, pc_id: String) -> Result<()> {
    plus::release(&app, &pc_id).await
}
