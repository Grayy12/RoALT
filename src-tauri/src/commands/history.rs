use std::path::Path;

use tauri::{AppHandle, State};

use super::now_ms;
use crate::App;
use crate::error::{AppError, Result};
use crate::model::*;

#[tauri::command]
pub fn away_report() -> Option<NightReport> {
    crate::activity::pending()
}

#[tauri::command]
pub fn away_dismiss() {
    crate::activity::dismiss();
}

#[tauri::command(async)]
pub fn server_history(s: State<'_, App>, account_id: i64) -> Result<Vec<crate::model::ServerVisit>> {
    s.db.servers(account_id)
}

#[tauri::command(async)]
pub fn server_history_recent(s: State<'_, App>) -> Result<Vec<crate::model::PlayedServer>> {
    s.db.recent_servers()
}

#[tauri::command(async)]
pub fn crashes_list(s: State<'_, App>) -> Result<Vec<Crash>> {
    s.db.crashes()
}

#[tauri::command]
pub fn crash_open_log(app: AppHandle, s: State<'_, App>, id: i64) -> Result<()> {
    use tauri_plugin_opener::OpenerExt;
    let path = s.db.crash_log(id)?;
    if !Path::new(&path).is_file() {
        return Err(AppError::Invalid(tr!("That client log is gone; Roblox deletes old logs.")));
    }
    app.opener().open_path(path, None::<&str>).map_err(|e| AppError::Internal(e.to_string()))
}

#[tauri::command(async)]
pub fn playtime_list(s: State<'_, App>) -> Result<Vec<PlaytimeRow>> {
    s.db.playtime()
}
#[tauri::command(async)]
pub fn playtime_days(s: State<'_, App>) -> Result<Vec<PlaytimeDay>> {
    s.db.playtime_days()
}

pub(super) fn csv_line<S: AsRef<str>>(cells: &[S]) -> String {
    let cell = |c: &S| {
        let c = c.as_ref();
        let c = if c.starts_with(['=', '+', '-', '@']) { format!("'{c}") } else { c.to_owned() };
        if c.contains([',', '"', '\n', '\r']) { format!("\"{}\"", c.replace('"', "\"\"")) } else { c }
    };
    cells.iter().map(cell).collect::<Vec<_>>().join(",") + "\r\n"
}

fn write_csv<const N: usize>(path: &str, head: [&str; N], rows: &[[String; N]]) -> Result<()> {
    let text = rows.iter().fold(format!("\u{feff}{}", csv_line(&head)), |text, row| text + &csv_line(row));
    crate::vault::backup::write_atomic(Path::new(path), text.as_bytes())
}

#[tauri::command]
pub async fn crashes_export(s: State<'_, App>, path: String) -> Result<()> {
    write_csv(&path, ["When", "Account", "Kind", "Seconds", "Place ID", "Reason", "Verdict"], &s.db.crash_cells()?)
}

#[tauri::command(async)]
pub fn activity_list(s: State<'_, App>, since: Option<i64>) -> Result<Vec<ActivityEvent>> {
    s.db.events(since.unwrap_or_else(|| now_ms() - 14 * 24 * 3_600_000))
}

#[tauri::command]
pub async fn activity_export(s: State<'_, App>, path: String) -> Result<()> {
    write_csv(&path, ["When", "Account", "Kind", "Instance", "Detail"], &s.db.event_cells()?)
}

#[tauri::command]
pub async fn playtime_export(s: State<'_, App>, path: String) -> Result<()> {
    write_csv(&path, ["Day", "Account", "Minutes"], &s.db.playtime_day_cells()?)
}
