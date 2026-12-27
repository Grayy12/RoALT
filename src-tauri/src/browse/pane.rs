use std::sync::atomic::Ordering;

use serde::Deserialize;
use tauri::{AppHandle, Manager, Webview};
#[cfg(not(target_os = "linux"))]
use tauri::{LogicalPosition, LogicalSize};
use ts_rs::TS;

#[cfg(target_os = "linux")]
use super::EMBEDDED;
use super::{LABEL, PANE_SHOWN};
#[cfg(target_os = "linux")]
use crate::error::AppError;
use crate::error::Result;
use crate::webview;

#[derive(Deserialize, TS, Clone, Copy, Debug)]
#[ts(export)]
pub struct PaneRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

pub fn window_shown(app: &AppHandle, shown: bool) {
    #[cfg(target_os = "linux")]
    if !EMBEDDED.load(Ordering::Acquire) {
        return;
    }
    let Some(wv) = app.get_webview(LABEL) else { return };
    if let Err(e) = if shown && PANE_SHOWN.load(Ordering::Relaxed) { wv.show() } else { wv.hide() } {
        log::debug!("Browse: could not follow the main window: {e}");
    }
    webview::memory_target(&wv, !shown);
}

#[cfg(target_os = "linux")]
fn pixels(rect: PaneRect) -> (i32, i32, i32, i32) {
    (
        rect.x.round() as i32,
        rect.y.round() as i32,
        rect.width.max(1.0).round() as i32,
        rect.height.max(1.0).round() as i32,
    )
}

#[cfg(target_os = "linux")]
fn browse_fixed(gtk_window: &gtk::ApplicationWindow) -> gtk::Fixed {
    use gtk::prelude::*;
    const KEY: &str = "roalt-browse-fixed";
    if let Some(ptr) = unsafe { gtk_window.data::<gtk::Fixed>(KEY) } {
        return unsafe { ptr.as_ref() }.clone();
    }
    let fixed = gtk::Fixed::new();
    fixed.set_halign(gtk::Align::Fill);
    fixed.set_valign(gtk::Align::Fill);
    fixed.set_hexpand(true);
    fixed.set_vexpand(true);
    let content = gtk_window.child();
    let overlay = gtk::Overlay::new();
    if let Some(content) = &content {
        if let Some(container) = content.parent().and_then(|p| p.downcast::<gtk::Container>().ok()) {
            container.remove(content);
        }
        overlay.set_child(Some(content));
    }
    overlay.add_overlay(&fixed);
    overlay.set_overlay_pass_through(&fixed, true);
    gtk_window.add(&overlay);
    fixed.set_no_show_all(true);
    overlay.show();
    fixed.show();
    unsafe { gtk_window.set_data(KEY, fixed.clone()) };
    fixed
}

#[cfg(target_os = "linux")]
pub(super) fn embed_linux(wv: &Webview, rect: PaneRect) -> Result<()> {
    use gtk::prelude::*;
    let (x, y, width, height) = pixels(rect);
    let (tx, rx) = std::sync::mpsc::channel::<bool>();
    wv.with_webview(move |pv| {
        let w: gtk::Widget = pv.inner().upcast();
        let ok = if let Some(toplevel) = w.toplevel()
            && let Some(gtk_window) = toplevel.downcast_ref::<gtk::ApplicationWindow>()
        {
            let fixed = browse_fixed(gtk_window);
            if let Some(parent) = w.parent()
                && let Some(container) = parent.downcast_ref::<gtk::Container>()
            {
                container.remove(&w);
            }
            fixed.put(&w, x, y);
            w.set_size_request(width, height);
            EMBEDDED.store(true, Ordering::Release);
            if PANE_SHOWN.load(Ordering::Relaxed) && crate::main_shown() {
                w.show_all();
            } else {
                w.hide();
            }
            true
        } else {
            log::warn!("Browse: could not find the main GTK window to embed the page in");
            false
        };
        let _ = tx.send(ok);
    })?;
    match rx.recv_timeout(std::time::Duration::from_secs(3)) {
        Ok(true) => Ok(()),
        Ok(false) => Err(AppError::Internal("Could not embed Browse pane into GTK window.".into())),
        Err(_) => Err(AppError::Internal("Timed out embedding Browse pane into GTK window.".into())),
    }
}

pub(super) fn place(wv: &Webview, rect: PaneRect) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        use gtk::prelude::*;
        let (x, y, width, height) = pixels(rect);
        wv.with_webview(move |pv| {
            let w: gtk::Widget = pv.inner().upcast();
            if let Some(parent) = w.parent()
                && let Some(fixed) = parent.downcast_ref::<gtk::Fixed>()
            {
                fixed.move_(&w, x, y);
                w.set_size_request(width, height);
            }
        })?;
        Ok(())
    }
    #[cfg(not(target_os = "linux"))]
    {
        wv.set_position(LogicalPosition::new(rect.x, rect.y))?;
        wv.set_size(LogicalSize::new(rect.width.max(1.0), rect.height.max(1.0)))?;
        Ok(())
    }
}
