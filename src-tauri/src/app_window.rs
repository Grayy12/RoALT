use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use tauri::window::Color;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

#[cfg(not(windows))]
use super::startup::fatal;
#[cfg(windows)]
use super::startup::fatal_webview2;
use super::{App, activity, browse, commands, discord, model, platform, qa, splash, tray, webview};

pub(super) fn main_window(
    app: &AppHandle,
    data_dir: &Path,
    skip_splash: bool,
    seasonal: bool,
    hidden: bool,
) -> std::result::Result<(), String> {
    let failed = |e: tauri::Error| -> ! {
        log::error!("main window failed: {e}");
        #[cfg(windows)]
        fatal_webview2();
        #[cfg(not(windows))]
        fatal(&tr!("RoALT failed to start: {why}", why = e));
    };
    let bg = Color(10, 10, 10, 255);

    let mut builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("RoALT")
        .inner_size(splash::DEFAULT.0, splash::DEFAULT.1)
        .visible(false)
        .background_color(bg)
        .general_autofill_enabled(false)
        .on_navigation(in_app);
    #[cfg(windows)]
    {
        builder = builder.decorations(false).data_directory(data_dir.join("webview"));
    }
    #[cfg(target_os = "macos")]
    {
        let _ = data_dir;
        builder = builder.decorations(true).title_bar_style(tauri::TitleBarStyle::Overlay).hidden_title(true);
    }
    #[cfg(target_os = "linux")]
    {
        builder = builder.decorations(false).data_directory(data_dir.join("webview"));
        if std::env::var("WEBKIT_DISABLE_COMPOSITING_MODE").as_deref() == Ok("1")
            || std::env::var("WEBKIT_DISABLE_DMABUF_RENDERER").as_deref() == Ok("1")
        {
            builder = builder.initialization_script("window.__ROALT_WITHOUT_GPU = true;");
        }
    }
    if skip_splash || hidden {
        builder = builder.initialization_script("window.__ROALT_SKIP_SPLASH = true;");
    }
    if seasonal {
        builder = builder.initialization_script("window.__ROALT_SEASONAL = true;");
    }
    if let Some(args) = cdp_args() {
        builder = builder.additional_browser_args(&args);
    }
    let w = match builder.build() {
        Ok(w) => w,
        Err(e) => failed(e),
    };
    webview::watch_page_process(&w);
    if let Err(e) = splash::start(app, &w, skip_splash, hidden) {
        failed(e);
    }
    if hidden {
        set_main_shown(app, false);
    }
    Ok(())
}

pub(crate) fn cdp_args() -> Option<String> {
    #[cfg(debug_assertions)]
    if let Ok(port) = std::env::var("ROALT_CDP_PORT") {
        return Some(format!(
            "--remote-debugging-port={port} --disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection"
        ));
    }
    None
}

pub(super) fn main_only(
    handler: impl Fn(tauri::ipc::Invoke) -> bool + Send + Sync + 'static,
) -> impl Fn(tauri::ipc::Invoke) -> bool + Send + Sync + 'static {
    move |invoke| {
        if invoke.message.webview_ref().label() != "main" {
            log::warn!(
                "refused command {} from window {}",
                invoke.message.command(),
                invoke.message.webview_ref().label()
            );
            invoke.resolver.reject("not allowed");
            return true;
        }
        let app = invoke.message.webview_ref().app_handle().clone();
        if app.try_state::<App>().is_some_and(|s| qa::refuses(&s.db, invoke.message.command())) {
            invoke.resolver.reject(tr!("This QA build is locked. Sign in with Roblox, or go back to stable."));
            return true;
        }
        handler(invoke)
    }
}

fn in_app(url: &url::Url) -> bool {
    let host = url.host_str();
    (host == Some("tauri.localhost") && url.port().is_none() && url.username().is_empty() && url.password().is_none())
        || url.scheme() == "tauri"
        || (cfg!(debug_assertions) && host == Some("localhost"))
}

static MAIN_SHOWN: AtomicBool = AtomicBool::new(true);

pub(crate) fn main_shown() -> bool {
    MAIN_SHOWN.load(Ordering::Relaxed)
}

pub(crate) fn set_main_shown(app: &AppHandle, shown: bool) {
    if MAIN_SHOWN.swap(shown, Ordering::Relaxed) == shown {
        return;
    }
    let now = commands::now_ms();
    if shown {
        activity::came_back(app, now);
    } else {
        activity::went_away(now);
    }
    if let Some(wv) = app.get_webview("main") {
        if let Err(e) = if shown { wv.show() } else { wv.hide() } {
            log::warn!("could not tell the page it is {}: {e}", if shown { "shown" } else { "hidden" });
        }
        webview::memory_target(&wv, !shown);
    }
    browse::window_shown(app, shown);
}

#[derive(Debug, PartialEq)]
pub(super) enum Close {
    Hide,
    Ask,
    BrowseFirst,
    Exit,
}

pub(super) fn close_action(to_tray: bool, supervising: bool, browse_open: bool) -> Close {
    match (to_tray, supervising, browse_open) {
        (true, ..) => Close::Hide,
        (_, true, _) => Close::Ask,
        (_, _, true) => Close::BrowseFirst,
        _ => Close::Exit,
    }
}

fn supervising(s: &App, v: &model::Settings) -> bool {
    s.tracker.any_running()
        && (v.auto_rejoin || v.auto_restart_on_crash || !s.tracker.afk_clients().is_empty() || discord::configured(s))
}

pub(crate) fn hide_main(window: &tauri::Window) {
    if let Err(e) = window.hide() {
        log::warn!("could not hide the main window to the tray: {e}");
    }
    set_main_shown(window.app_handle(), false);
}

pub(super) fn on_window_event(window: &tauri::Window, event: &WindowEvent) {
    if let WindowEvent::Resized(_) = event
        && window.label() == "main"
    {
        let shown = window.is_visible().unwrap_or(true) && !window.is_minimized().unwrap_or(false);
        set_main_shown(window.app_handle(), shown);
    }
    if let WindowEvent::Focused(true) = event
        && window.label() == "main"
    {
        tray::clear_error_progress(window.app_handle());
    }
    if let WindowEvent::Destroyed = event
        && window.label() == "main"
    {
        commands::client_windows::close_layout_previews(window.app_handle());
    }
    if let WindowEvent::CloseRequested { api, .. } = event
        && window.label() == "main"
    {
        let (to_tray, watching) = window.try_state::<App>().map_or((false, false), |s| {
            match s.db.settings().inspect_err(|e| log::debug!("close: could not read settings, exiting: {e}")) {
                Ok(v) => (v.close_to_tray, supervising(&s, &v)),
                Err(_) => (false, false),
            }
        });
        let action = close_action(to_tray && platform::tray_visible(), watching, browse::is_open());
        if action == Close::Hide {
            api.prevent_close();
            hide_main(window);
        } else if action == Close::Ask {
            api.prevent_close();
            tray::show_main(window.app_handle());
            let _ = window.emit("app://close-ask", ());
        } else if action == Close::BrowseFirst {
            api.prevent_close();
            let window = window.clone();
            std::thread::spawn(move || {
                browse::close(window.app_handle());
                if let Err(e) = window.close() {
                    log::warn!("could not close the main window after Browse: {e}");
                }
            });
        }
    }
}
