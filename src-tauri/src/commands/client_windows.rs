use std::time::Duration;

use tauri::{AppHandle, Manager, State, WebviewUrl, WebviewWindowBuilder};

use super::{blocking, check_window_size, instances_changed};
use crate::App;
use crate::error::{AppError, Result};
use crate::instances::limits;
use crate::instances::window;
use crate::model::*;

#[tauri::command]
pub async fn instance_take_control(app: AppHandle, s: State<'_, App>, id: String, on: bool) -> Result<()> {
    if !s.tracker.set_held(&id, on) {
        return Err(AppError::NotFound);
    }
    let account_id = s.tracker.get(&id).map(|i| i.account_id);
    crate::activity::record(&app, account_id, Some(&id), ActivityKind::Held, Some(if on { "on" } else { "off" }));
    crate::instances::rejoin::retry_now();
    instances_changed(&app);
    let Some(pid) = client_pid(&s, &id)?.filter(|_| on) else { return Ok(()) };
    if s.tracker.get(&id).is_some_and(|i| i.micro) {
        let id2 = id.clone();
        blocking(move || window::micro(&id2, pid, false, (0, 0))).await??;
        s.tracker.set_micro(&id, None);
        instances_changed(&app);
    }
    tauri::async_runtime::spawn_blocking(move || crate::instances::audio::set_mute(pid, false));
    blocking(move || window::show(pid, window::Show::Focus)).await?
}

fn client_pid(s: &App, id: &str) -> Result<Option<u32>> {
    s.tracker.get(id).ok_or(AppError::NotFound)?;
    Ok(s.tracker.clients().into_iter().find(|c| c.0 == id).map(|c| c.1))
}

fn not_started() -> AppError {
    AppError::Invalid(tr!("That client hasn't started yet, or has closed."))
}

#[tauri::command]
pub async fn instance_thumbnail(s: State<'_, App>, id: String, max_w: u32, known: u32) -> Result<tauri::ipc::Response> {
    s.tracker.get(&id).ok_or(AppError::NotFound)?;
    let pid = s.tracker.window_pid(&id);
    let max_w = (max_w > 0).then(|| max_w.clamp(16, 1280));
    let preview = blocking(move || window::preview(pid, max_w, false)).await?;
    Ok(tauri::ipc::Response::new(preview.to_bytes(known)))
}

#[tauri::command]
pub fn instance_thumbs(
    app: AppHandle,
    s: State<'_, App>,
    places: Vec<crate::instances::thumbs::ThumbPlace>,
) -> Result<()> {
    #[cfg(windows)]
    {
        let w = app.get_webview_window("main").ok_or(AppError::NotFound)?;
        let dest = windows::Win32::Foundation::HWND(w.hwnd()?.0 as _);
        let window_of = |id: &str| {
            let pid = client_pid(&s, id).ok().flatten()?;
            crate::instances::process::main_window(pid).filter(|&(_, minimized)| !minimized).map(|(h, _)| h)
        };
        crate::instances::thumbs::place(dest, w.scale_factor()?, &places, window_of);
    }
    #[cfg(not(windows))]
    let _ = (app, s, places);
    Ok(())
}

#[tauri::command]
pub async fn instance_show(s: State<'_, App>, id: String, what: crate::instances::window::Show) -> Result<()> {
    let pid = client_pid(&s, &id)?.ok_or_else(not_started)?;
    blocking(move || window::show(pid, what)).await?
}

#[tauri::command]
pub async fn instances_show_all(s: State<'_, App>, what: crate::instances::window::Show) -> Result<()> {
    if what == window::Show::Focus {
        return Err(AppError::Invalid(tr!("Only one client can be in front.")));
    }
    let pids: Vec<u32> = s.tracker.clients().into_iter().map(|c| c.1).collect();
    blocking(move || window::show_all(&pids, what)).await
}

#[tauri::command]
pub async fn instance_micro(
    app: AppHandle,
    s: State<'_, App>,
    id: String,
    on: bool,
    size: Option<(u32, u32)>,
) -> Result<(u32, u32)> {
    let pid = client_pid(&s, &id)?.ok_or_else(not_started)?;
    let id2 = id.clone();
    let v = s.db.settings()?;
    let inst = s.tracker.get(&id);
    let own = inst.as_ref().and_then(|i| s.db.account(i.account_id).ok()?.profile);
    let rule = inst.and_then(|i| s.db.game_rule_for(&i));
    let v = crate::performance::layered(&v, rule.as_ref(), own.as_ref());
    let wanted = size.unwrap_or((v.micro_width, v.micro_height));
    check_window_size(wanted)?;
    let size = blocking(move || window::micro(&id2, pid, on, wanted)).await??;
    s.tracker.set_micro(&id, on.then_some(wanted));
    instances_changed(&app);
    Ok(size)
}

#[tauri::command]
pub async fn instances_tile(app: AppHandle, s: State<'_, App>, micro: bool) -> Result<usize> {
    let v = s.db.settings()?;
    let layout_on = v.window_layout != WindowLayout::Off;
    let played = if layout_on { limits::played(&s) } else { Vec::new() };
    let account_of = |id: &str| s.tracker.get(id).map(|i| i.account_id);
    let left_alone = |id: &str| s.tracker.get(id).is_some_and(|i| i.held || played.contains(&i.account_id));
    let clients: Vec<(String, u32)> =
        s.tracker.clients().into_iter().filter(|c| !left_alone(&c.0)).map(|c| (c.0, c.1)).collect();
    let Some(area) = crate::instances::layout_area(&app, &v.launch_monitor) else {
        log::warn!("monitor unreadable, nothing laid out");
        return Ok(0);
    };
    let size = micro.then_some((v.micro_width, v.micro_height));
    s.tracker.layout_gen.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let cells = blocking(move || window::tile(&clients, area, size)).await?;
    for (id, placed) in &cells {
        if let Some(small) = placed {
            s.tracker.set_micro(id, *small);
        }
    }
    if layout_on {
        s.tracker.set_slots(
            cells.iter().filter_map(|(id, _)| account_of(id)).collect(),
            !micro && v.window_layout == WindowLayout::Fit,
        );
        let mut rest: Vec<i64> = s
            .tracker
            .list()
            .into_iter()
            .filter(|i| i.state != crate::model::InstanceState::Exited && !played.contains(&i.account_id))
            .map(|i| i.account_id)
            .collect();
        for a in s.tracker.pending_slots() {
            if !played.contains(&a) && !rest.contains(&a) {
                rest.push(a);
            }
        }
        s.tracker.reserve_slots(&rest, false);
    }
    instances_changed(&app);
    Ok(cells.iter().filter(|c| c.1.is_some()).count())
}

#[tauri::command]
pub fn monitors(app: AppHandle) -> Result<Vec<crate::model::MonitorInfo>> {
    let primary = app.primary_monitor()?.and_then(|m| m.name().cloned());
    Ok(app
        .available_monitors()?
        .into_iter()
        .filter_map(|m| {
            let id = m.name()?.clone();
            let size = m.size();
            Some(crate::model::MonitorInfo {
                primary: primary.as_ref() == Some(&id),
                id,
                width: size.width,
                height: size.height,
            })
        })
        .collect())
}

const PREVIEW_FOR: Duration = Duration::from_secs(6);
static PREVIEW_ROUND: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[tauri::command]
pub async fn layout_preview(app: AppHandle, s: State<'_, App>, account_ids: Vec<i64>, running: String) -> Result<()> {
    use std::sync::atomic::Ordering;
    use tauri::{PhysicalPosition, PhysicalSize};
    let v = s.db.settings()?;
    if v.window_layout == WindowLayout::Off {
        return Err(AppError::Invalid(tr!("Pick Fit or Tiny to see where the windows go.")));
    }
    let accounts = s.db.accounts()?;
    let played = limits::played(&s);
    let ids: Vec<i64> =
        account_ids.iter().copied().filter(|id| accounts.iter().any(|a| a.id == *id) && !played.contains(id)).collect();
    let area = crate::instances::layout_area(&app, &v.launch_monitor)
        .ok_or(AppError::Internal("monitor unreadable".into()))?;
    let (slots, live) = s.tracker.preview_slots(&ids);
    let frame = crate::instances::frame_size(s.tracker.clients().iter().map(|c| c.1));
    let name = |id: i64| {
        accounts
            .iter()
            .find(|a| a.id == id)
            .map(|a| crate::launcher::bulk::shown_name(a, v.streamer_mode))
            .unwrap_or_default()
    };
    let cells: Vec<serde_json::Value> = slots
        .iter()
        .enumerate()
        .filter_map(|(slot, &account)| {
            let ((x, y, w, h), _) = window::slot_rect(v.window_layout, slot, slots.len(), area, frame, (v.micro_width, v.micro_height))?;
            let order = ids.contains(&account).then(|| account_ids.iter().position(|&a| a == account).map(|i| i + 1)).flatten();
            Some(serde_json::json!({ "x": x - area.0, "y": y - area.1, "w": w, "h": h, "order": order, "name": name(account), "running": order.is_none() && live.contains(&account) }))
        })
        .collect();
    if cells.is_empty() {
        return Err(AppError::Invalid(tr!("Pick accounts to see where their windows go.")));
    }
    let data = serde_json::json!({ "cells": cells, "running": running });
    close_layout_previews(&app);
    let label = format!("{PREVIEW}-{}", PREVIEW_ROUND.fetch_add(1, Ordering::Relaxed) + 1);
    let mut builder = WebviewWindowBuilder::new(&app, &label, WebviewUrl::App("index.html".into()));
    if let Some(args) = crate::cdp_args() {
        builder = builder.additional_browser_args(&args);
    }
    let w = builder
        .initialization_script(format!("window.__ROALT_LAYOUT_PREVIEW__ = {data};"))
        .title("RoALT")
        .data_directory(s.data_dir.join("webview"))
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focused(false)
        .focusable(false)
        .resizable(false)
        .visible(false)
        .on_page_load(|w, p| {
            if p.event() == tauri::webview::PageLoadEvent::Finished {
                let _ = w.show();
            }
        })
        .build()?;
    let timer = (app.clone(), label);
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(PREVIEW_FOR).await;
        if let Some(w) = timer.0.get_webview_window(&timer.1) {
            let _ = w.destroy();
        }
    });
    let placed = w
        .set_position(PhysicalPosition::new(area.0, area.1))
        .and_then(|()| w.set_size(PhysicalSize::new(area.2.max(1) as u32, area.3.max(1) as u32)))
        .and_then(|()| w.set_ignore_cursor_events(true));
    if let Err(e) = placed {
        let _ = w.destroy();
        return Err(e.into());
    }
    Ok(())
}

const PREVIEW: &str = "layout-preview";

#[tauri::command]
pub fn layout_preview_stop(app: AppHandle) {
    close_layout_previews(&app);
}

pub fn close_layout_previews(app: &AppHandle) {
    for (label, w) in app.webview_windows() {
        if label.starts_with(PREVIEW) {
            let _ = w.destroy();
        }
    }
}
