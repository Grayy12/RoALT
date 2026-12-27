use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::Ordering;

use tauri::webview::{NewWindowResponse, PageLoadEvent, WebviewBuilder};
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, WebviewUrl};
use url::Url;

#[cfg(target_os = "linux")]
use super::EMBEDDED;
#[cfg(not(windows))]
use super::page_events::play;
use super::page_events::{watch_page, watch_play};
#[cfg(target_os = "linux")]
use super::pane::embed_linux;
use super::pane::{PaneRect, place};
#[cfg(target_os = "linux")]
use super::purchase_lock::purchase_guard_js;
use super::purchase_lock::{guard_purchases, money_page, set_lock};
use super::{ACTIVE, BrowseBlocked, BrowsePage, CARD_JS, LABEL, LOCK, PANE_SHOWN, path_of};
use crate::App;
use crate::error::{AppError, Result};
use crate::vault::Secret;
use crate::webview;

struct Open {
    account_id: i64,
    user_id: i64,
    pid: u32,
    profile: PathBuf,
}

static OPEN: Mutex<Option<Open>> = Mutex::new(None);

pub(super) fn open(
    app: &AppHandle,
    data_dir: &Path,
    account_id: i64,
    user_id: i64,
    cookie: Secret,
    url: Url,
    rect: PaneRect,
) -> Result<()> {
    let mut slot = OPEN.lock().unwrap_or_else(|e| e.into_inner());
    if app.state::<App>().vault.is_locked() {
        return Err(AppError::Locked);
    }
    if slot.as_ref().is_some_and(|o| o.account_id == account_id)
        && let Some(wv) = app.get_webview(LABEL)
    {
        place(&wv, rect)?;
        if wv.url().ok().as_ref() != Some(&url) {
            wv.navigate(url)?;
        }
        return Ok(());
    }
    if let Some(o) = slot.take() {
        end(app, o, true);
    }
    ACTIVE.store(true, Ordering::Release);
    match create(app, data_dir, account_id, user_id, cookie, url, rect) {
        Ok(o) => {
            *slot = Some(o);
            Ok(())
        }
        Err(e) => {
            ACTIVE.store(false, Ordering::Release);
            Err(e)
        }
    }
}

fn create(
    app: &AppHandle,
    data_dir: &Path,
    account_id: i64,
    user_id: i64,
    cookie: Secret,
    url: Url,
    rect: PaneRect,
) -> Result<Open> {
    let profile = webview::session_profile(data_dir, account_id);
    if profile.join(webview::OPEN_MARK).exists() {
        webview::remove_profile(&profile);
    }
    webview::mark_open(&profile);
    let window = app.get_window("main").ok_or_else(|| AppError::Internal("the main window is missing".into()))?;
    if let Ok(v) = app.state::<App>().db.settings() {
        set_lock(v.lock_purchases);
    }
    let (links, pages, refused) = (app.clone(), app.clone(), app.clone());
    let mut builder = WebviewBuilder::new(LABEL, WebviewUrl::External(webview::parse_url("about:blank")?))
        .incognito(false)
        .devtools(cfg!(debug_assertions))
        .general_autofill_enabled(false)
        .on_navigation(move |url| {
            #[cfg(not(windows))]
            if url.scheme().eq_ignore_ascii_case("roblox-player") {
                play(&refused, account_id, url.as_str());
                return false;
            }
            let why = if webview::creating(url) {
                Some(BrowseBlocked::Create)
            } else if LOCK.load(Ordering::Relaxed) && money_page(url) {
                Some(BrowseBlocked::Money)
            } else {
                None
            };
            if let Some(why) = why {
                let _ = refused.emit("browse://blocked", why);
                return false;
            }
            webview::allowed(url)
        })
        .on_new_window(move |url, _| {
            if webview::allowed(&url)
                && let Some(wv) = links.get_webview(LABEL)
                && let Err(e) = wv.navigate(url)
            {
                log::debug!("Browse: a link for a new window didn't open: {e}");
            }
            NewWindowResponse::Deny
        })
        .on_download(|_, _| false)
        .on_page_load(move |_, p| {
            if p.event() == PageLoadEvent::Finished && p.url().host_str() == Some("www.roblox.com") {
                pages.state::<App>().vault.touch();
                let _ = pages.emit("browse://page", BrowsePage { account_id, path: path_of(p.url()) });
            }
        });
    #[cfg(any(windows, target_os = "linux"))]
    {
        builder = builder.data_directory(profile.clone());
    }
    #[cfg(target_os = "linux")]
    {
        builder = builder
            .initialization_script(CARD_JS)
            .initialization_script(purchase_guard_js(LOCK.load(Ordering::Relaxed)));
        EMBEDDED.store(false, Ordering::Release);
    }
    #[cfg(target_os = "macos")]
    {
        builder = builder.data_store_identifier(webview::store_id_for_account(account_id));
    }
    let wv = window.add_child(
        builder,
        LogicalPosition::new(rect.x, rect.y),
        LogicalSize::new(rect.width.max(1.0), rect.height.max(1.0)),
    )?;
    let set_up = || -> Result<u32> {
        PANE_SHOWN.store(false, Ordering::Relaxed);
        wv.hide()?;
        let card = zeroize::Zeroizing::new(CARD_JS.to_owned());
        let pid = tauri::async_runtime::block_on(webview::harden(&wv, Some(cookie), Some(card), false))?;
        webview::clear_cookies(&wv, false);
        watch_play(&wv, app.clone(), account_id)?;
        watch_page(&wv, app.clone(), account_id)?;
        guard_purchases(&wv, app.clone(), user_id)?;
        #[cfg(target_os = "linux")]
        embed_linux(&wv, rect)?;
        wv.navigate(url)?;
        Ok(pid)
    };
    let pid = set_up().inspect_err(|_| {
        let _ = wv.close();
    })?;
    watch_cookie(app.clone(), account_id, user_id, pid);
    Ok(Open { account_id, user_id, pid, profile })
}

fn watch_cookie(app: AppHandle, account_id: i64, user_id: i64, pid: u32) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(60));
            let still = OPEN
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                .is_some_and(|o| o.pid == pid && o.account_id == account_id);
            let Some(wv) = app.get_webview(LABEL).filter(|_| still) else { return };
            let Ok(Some(now)) = wv.cookies().map(webview::pick_roblosecurity) else { continue };
            let s = app.state::<App>();
            let stored = crate::launcher::account_cookie(&s, account_id);
            if !stored.is_ok_and(|c| c.expose() == now.expose()) && !s.vault.is_locked() {
                crate::commands::sign_in::keep_session_cookie(&app, account_id, user_id, now);
            }
        }
    });
}

pub fn close(app: &AppHandle) {
    close_then(app, || {});
}

pub fn close_then(app: &AppHandle, then: impl FnOnce()) {
    let mut slot = OPEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(o) = slot.take() {
        end(app, o, true);
    }
    ACTIVE.store(false, Ordering::Release);
    then();
}

pub fn close_if(app: &AppHandle, account_id: i64) {
    let mut slot = OPEN.lock().unwrap_or_else(|e| e.into_inner());
    if slot.as_ref().is_some_and(|o| o.account_id == account_id) {
        if let Some(o) = slot.take() {
            end(app, o, false);
        }
        ACTIVE.store(false, Ordering::Release);
    }
}

fn end(app: &AppHandle, o: Open, keep: bool) {
    PANE_SHOWN.store(false, Ordering::Relaxed);
    if let Some(wv) = app.get_webview(LABEL) {
        let _ = wv.hide();
        if keep {
            match wv.cookies().map(webview::pick_roblosecurity) {
                Ok(Some(c)) => crate::commands::sign_in::keep_session_cookie(app, o.account_id, o.user_id, c),
                Ok(None) => {
                    log::warn!("Browse closed signed out of Roblox; account {}'s cookie not changed", o.account_id)
                }
                Err(e) => log::warn!("could not read Browse's cookies for account {}: {e}", o.account_id),
            }
        }
        if webview::clear_cookies(&wv, true) {
            webview::mark_closed(&o.profile);
        }
        if let Err(e) = wv.close() {
            log::debug!("could not close Browse: {e}");
        }
    }
    webview::wait_for_exit(o.pid);
}
