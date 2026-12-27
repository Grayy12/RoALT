mod page_events;
mod pane;
mod purchase_lock;
mod session;

#[cfg(test)]
mod tests;

use std::sync::atomic::{AtomicBool, Ordering};

use pane::{PaneRect, place};
use serde::{Deserialize, Serialize};
use session::open;
use tauri::{AppHandle, Manager, State};
use ts_rs::TS;
use url::Url;

use crate::App;
use crate::error::{AppError, Result};
use crate::webview;

pub use pane::window_shown;
pub use purchase_lock::set_lock;
pub use session::{close, close_if, close_then};

const LABEL: &str = "browse";
const ROBLOX: &str = "https://www.roblox.com/";
static ACTIVE: AtomicBool = AtomicBool::new(false);

pub fn is_open() -> bool {
    ACTIVE.load(Ordering::Acquire)
}

static LOCK: AtomicBool = AtomicBool::new(true);

#[derive(Serialize, TS, Clone, Copy, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum BrowseBlocked {
    Create,
    Robux,
    Money,
    SignOut,
}

#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BrowsePage {
    pub account_id: i64,
    pub path: String,
}

const CARD_JS: &str = include_str!("browse_card.js");

#[derive(Serialize, Deserialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PageCard {
    pub user_id: i64,
    pub title: String,
    pub toggle: String,
    pub rows: Vec<(String, String)>,
    pub note: Option<String>,
    pub top_title: String,
    pub top: Vec<(String, String)>,
}

impl PageCard {
    fn clipped(mut self) -> Self {
        let cut = |s: &mut String| *s = s.chars().take(120).collect();
        self.rows.truncate(20);
        self.top.truncate(10);
        for (a, b) in self.rows.iter_mut().chain(self.top.iter_mut()) {
            cut(a);
            cut(b);
        }
        for s in [&mut self.title, &mut self.toggle, &mut self.top_title] {
            cut(s);
        }
        if let Some(n) = &mut self.note {
            cut(n);
        }
        self
    }
}

#[tauri::command]
pub fn browse_card(app: AppHandle, card: Option<PageCard>) -> Result<()> {
    let Some(wv) = app.get_webview(LABEL) else { return Ok(()) };
    let json = serde_json::to_string(&card.map(PageCard::clipped)).map_err(|e| AppError::Internal(e.to_string()))?;
    wv.eval(format!("window.__roaltCard&&window.__roaltCard({json})"))?;
    Ok(())
}

#[derive(Deserialize, TS, Clone, Copy, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum BrowseNav {
    Back,
    Forward,
    Reload,
}

fn page_url(path: &str) -> Result<Url> {
    let refused = || AppError::Invalid(tr!("That page isn't available in Browse."));
    let url = Url::parse(ROBLOX).and_then(|base| base.join(path.trim_start_matches('/'))).map_err(|_| refused())?;
    if url.host_str() != Some("www.roblox.com") || !webview::allowed(&url) {
        return Err(refused());
    }
    Ok(url)
}

fn path_of(url: &Url) -> String {
    let path = url.path().trim_start_matches('/');
    url.query().map_or_else(|| path.to_owned(), |q| format!("{path}?{q}"))
}

#[tauri::command]
pub async fn browse_open(
    app: AppHandle,
    s: State<'_, App>,
    account_id: i64,
    path: String,
    rect: PaneRect,
) -> Result<()> {
    if s.vault.is_locked() {
        return Err(AppError::Locked);
    }
    let url = page_url(&path)?;
    let a = s.db.account(account_id)?;
    let cookie = crate::launcher::account_cookie(&s, account_id)?;
    let data_dir = s.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || open(&app, &data_dir, a.id, a.user_id, cookie, url, rect)).await?
}

static PANE_SHOWN: AtomicBool = AtomicBool::new(false);
#[cfg(target_os = "linux")]
static EMBEDDED: AtomicBool = AtomicBool::new(false);

#[tauri::command]
pub fn browse_bounds(app: AppHandle, rect: PaneRect, shown: bool) -> Result<()> {
    let Some(wv) = app.get_webview(LABEL) else { return Ok(()) };
    PANE_SHOWN.store(shown, Ordering::Relaxed);
    #[cfg(target_os = "linux")]
    if !EMBEDDED.load(Ordering::Acquire) {
        return Ok(());
    }
    place(&wv, rect)?;
    if shown && crate::main_shown() {
        wv.show()?
    } else {
        wv.hide()?
    }
    Ok(())
}

#[tauri::command]
pub fn browse_nav(app: AppHandle, action: BrowseNav) -> Result<()> {
    let Some(wv) = app.get_webview(LABEL) else { return Ok(()) };
    #[cfg(windows)]
    wv.with_webview(move |pv| {
        let r = unsafe {
            pv.controller().CoreWebView2().and_then(|core| match action {
                BrowseNav::Back => core.GoBack(),
                BrowseNav::Forward => core.GoForward(),
                BrowseNav::Reload => core.Reload(),
            })
        };
        if let Err(e) = r {
            log::debug!("Browse: {action:?} failed: {e}");
        }
    })?;
    #[cfg(target_os = "macos")]
    wv.with_webview(move |pv| {
        use objc2_web_kit::WKWebView;
        unsafe {
            let view: &WKWebView = &*pv.inner().cast();
            match action {
                BrowseNav::Back => {
                    let _ = view.goBack();
                }
                BrowseNav::Forward => {
                    let _ = view.goForward();
                }
                BrowseNav::Reload => {
                    let _ = view.reload();
                }
            }
        }
    })?;
    #[cfg(target_os = "linux")]
    {
        let js = match action {
            BrowseNav::Back => "history.back()",
            BrowseNav::Forward => "history.forward()",
            BrowseNav::Reload => "location.reload()",
        };
        wv.eval(js)?;
    }
    Ok(())
}

#[tauri::command]
pub async fn browse_close(app: AppHandle) -> Result<()> {
    tauri::async_runtime::spawn_blocking(move || close(&app)).await?;
    Ok(())
}
