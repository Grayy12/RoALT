use std::sync::Mutex;
#[cfg(not(windows))]
use std::sync::atomic::Ordering;

use serde::Serialize;
#[cfg(not(windows))]
use tauri::Manager;
use tauri::{AppHandle, Emitter, Webview};
use ts_rs::TS;
#[cfg(windows)]
use url::Url;

#[cfg(not(windows))]
use super::{ACTIVE, LABEL};
use super::{BrowsePage, path_of};
use crate::error::Result;

#[cfg(windows)]
pub(super) fn watch_play(wv: &Webview, app: AppHandle, account_id: i64) -> Result<()> {
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_18;
    use webview2_com::{LaunchingExternalUriSchemeEventHandler, NavigationStartingEventHandler, take_pwstr};
    use windows::core::{Interface, PWSTR};
    wv.with_webview(move |pv| {
        let (top, other) = (app.clone(), app);
        let r = unsafe {
            pv.controller().CoreWebView2().and_then(|core| {
                let mut token = Default::default();
                let nav = NavigationStartingEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        let mut uri = PWSTR::null();
                        args.Uri(&mut uri)?;
                        play(&top, account_id, &take_pwstr(uri));
                    }
                    Ok(())
                }));
                core.add_NavigationStarting(&nav, &mut token)?;
                let ext = LaunchingExternalUriSchemeEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        args.SetCancel(true)?;
                        let mut uri = PWSTR::null();
                        args.Uri(&mut uri)?;
                        play(&other, account_id, &take_pwstr(uri));
                    }
                    Ok(())
                }));
                core.cast::<ICoreWebView2_18>()?.add_LaunchingExternalUriScheme(&ext, &mut token)
            })
        };
        if let Err(e) = r {
            log::warn!("Browse: Play buttons in frames won't launch (WebView2 too old?): {e}");
        }
    })?;
    Ok(())
}

#[cfg(not(windows))]
pub(super) fn watch_play(_wv: &Webview, _app: AppHandle, _account_id: i64) -> Result<()> {
    Ok(())
}

#[cfg(windows)]
pub(super) fn watch_page(wv: &Webview, app: AppHandle, account_id: i64) -> Result<()> {
    use webview2_com::{SourceChangedEventHandler, take_pwstr};
    use windows::core::PWSTR;
    wv.with_webview(move |pv| {
        let r = unsafe {
            pv.controller().CoreWebView2().and_then(|core| {
                let mut token = Default::default();
                let changed = SourceChangedEventHandler::create(Box::new(move |sender, _| {
                    if let Some(core) = sender {
                        let mut uri = PWSTR::null();
                        core.Source(&mut uri)?;
                        if let Ok(url) = Url::parse(&take_pwstr(uri))
                            && url.host_str() == Some("www.roblox.com")
                        {
                            let _ = app.emit("browse://page", BrowsePage { account_id, path: path_of(&url) });
                        }
                    }
                    Ok(())
                }));
                core.add_SourceChanged(&changed, &mut token)
            })
        };
        if let Err(e) = r {
            log::warn!("Browse: pages Roblox opens in place won't show their details button: {e}");
        }
    })?;
    Ok(())
}

#[cfg(not(windows))]
pub(super) fn watch_page(_wv: &Webview, app: AppHandle, account_id: i64) -> Result<()> {
    std::thread::spawn(move || {
        let mut last = String::new();
        loop {
            std::thread::sleep(std::time::Duration::from_millis(500));
            if !ACTIVE.load(Ordering::Acquire) {
                return;
            }
            let Some(wv) = app.get_webview(LABEL) else { return };
            if let Ok(url) = wv.url()
                && url.host_str() == Some("www.roblox.com")
            {
                let p = path_of(&url);
                if p != last {
                    last = p.clone();
                    let _ = app.emit("browse://page", BrowsePage { account_id, path: p });
                }
            }
        }
    });
    Ok(())
}

#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BrowsePlay {
    pub account_id: i64,
    pub target: crate::model::LaunchTarget,
}

pub(super) fn play(app: &AppHandle, account_id: i64, uri: &str) {
    static LAST: Mutex<Option<(std::time::Instant, String)>> = Mutex::new(None);
    if !uri.get(..14).is_some_and(|p| p.eq_ignore_ascii_case("roblox-player:")) {
        return;
    }
    let Some(target) = crate::launcher::uri::target_of_player_uri(uri) else {
        log::info!("Browse: a Roblox launch link RoALT can't read was ignored");
        return;
    };
    let key = format!("{target:?}");
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.as_ref().is_some_and(|(at, k)| *k == key && at.elapsed() < std::time::Duration::from_secs(3)) {
        return;
    }
    *last = Some((std::time::Instant::now(), key));
    let _ = app.emit("browse://play", BrowsePlay { account_id, target });
}
