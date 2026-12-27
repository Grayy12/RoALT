use std::sync::atomic::Ordering;

#[cfg(windows)]
use tauri::Emitter;
use tauri::{AppHandle, Webview};
use url::Url;

#[cfg(windows)]
use super::BrowseBlocked;
use super::LOCK;
use crate::error::Result;

pub fn set_lock(on: bool) {
    LOCK.store(on, Ordering::Relaxed);
}

#[cfg(any(windows, test))]
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(super) enum Spend {
    Free,
    Robux,
    Money,
}

pub(super) fn money_page(url: &Url) -> bool {
    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    let path = url.path().to_ascii_lowercase();
    let under = |p: &str| path == p || path.starts_with(&format!("{p}/"));
    host == "billing.roblox.com"
        || (host == "apis.roblox.com" && under("/payments-gateway"))
        || (matches!(host.as_str(), "www.roblox.com" | "roblox.com")
            && (under("/upgrades") || under("/premium") || under("/robux")))
}

#[cfg(any(windows, test))]
pub(super) fn spend_of(method: &str, url: &Url, body: Option<&[u8]>, me: i64) -> Option<Spend> {
    use serde_json::Value;
    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    let path = url.path().to_ascii_lowercase();
    if host == "billing.roblox.com" && (path.ends_with("/gamecard/redeem") || path.ends_with("/promocodes/redeem")) {
        return None;
    }
    if money_page(url) {
        return Some(Spend::Money);
    }
    if !(method.eq_ignore_ascii_case("POST") || method.eq_ignore_ascii_case("PATCH")) {
        return None;
    }
    let json = || body.and_then(|b| serde_json::from_slice::<Value>(b).ok());
    match host.as_str() {
        "games.roblox.com" if path.starts_with("/v1/vip-servers/") && path.ends_with("/subscription") => {
            let off = json().and_then(|v| v.get("active").and_then(Value::as_bool)) == Some(false);
            return Some(if off { Spend::Free } else { Spend::Robux });
        }
        "groups.roblox.com" if path == "/v1/groups/create" || path.ends_with("/name") || path.contains("/payouts") => {
            return Some(Spend::Robux);
        }
        "auth.roblox.com" if path.ends_with("/username") => return Some(Spend::Robux),
        "trades.roblox.com" if path.ends_with("/accept") => return Some(Spend::Robux),
        "trades.roblox.com" if path.ends_with("/send") || path.ends_with("/counter") => {
            let mine = |v: Value| -> Option<i64> {
                if let Some(o) = v.get("senderOffer") {
                    return o.get("robux").and_then(Value::as_i64);
                }
                let offers = v.get("offers")?.as_array()?;
                offers
                    .iter()
                    .find(|o| o.get("userId").and_then(Value::as_i64) == Some(me))?
                    .get("robux")
                    .and_then(Value::as_i64)
            };
            return if json().and_then(mine) == Some(0) { None } else { Some(Spend::Robux) };
        }
        _ => {}
    }
    let buys =
        matches!(host.as_str(), "economy.roblox.com" | "apis.roblox.com" | "catalog.roblox.com" | "games.roblox.com")
            && (path.contains("purchase")
                || (host == "games.roblox.com" && path.starts_with("/v1/games/vip-servers/")));
    if !buys {
        return None;
    }
    let price = json().and_then(|v| v.get("expectedPrice").and_then(Value::as_i64));
    Some(if price == Some(0) { Spend::Free } else { Spend::Robux })
}

#[cfg(any(windows, test))]
pub(super) fn signs_out(method: &str, url: &Url) -> bool {
    method.eq_ignore_ascii_case("POST")
        && url.host_str().is_some_and(|h| h.eq_ignore_ascii_case("auth.roblox.com"))
        && matches!(url.path().to_ascii_lowercase().as_str(), "/v1/logout" | "/v2/logout")
}

#[cfg(windows)]
pub(super) fn guard_purchases(wv: &Webview, app: AppHandle, me: i64) -> Result<()> {
    use webview2_com::Microsoft::Web::WebView2::Win32::{COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL, ICoreWebView2_2};
    use webview2_com::{WebResourceRequestedEventHandler, take_pwstr};
    use windows::core::{HSTRING, Interface, PWSTR, w};
    wv.with_webview(move |pv| {
        let r = unsafe {
            pv.controller().CoreWebView2().and_then(|core| {
                let env = core.cast::<ICoreWebView2_2>()?.Environment()?;
                for host in ["economy", "apis", "games", "catalog", "billing", "groups", "auth", "trades"] {
                    core.AddWebResourceRequestedFilter(
                        &HSTRING::from(format!("https://{host}.roblox.com/*")),
                        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                    )?;
                }
                let handler = WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let req = args.Request()?;
                    let (mut m, mut u) = (PWSTR::null(), PWSTR::null());
                    req.Method(&mut m)?;
                    req.Uri(&mut u)?;
                    let (method, uri) = (take_pwstr(m), take_pwstr(u));
                    let Ok(url) = Url::parse(&uri) else { return Ok(()) };
                    let refused = if signs_out(&method, &url) {
                        Some(BrowseBlocked::SignOut)
                    } else if LOCK.load(Ordering::Relaxed) {
                        let posts = method.eq_ignore_ascii_case("POST") || method.eq_ignore_ascii_case("PATCH");
                        let body = if posts { req.Content().ok().map(|s| read_stream(&s)) } else { None };
                        match spend_of(&method, &url, body.as_deref(), me) {
                            Some(Spend::Robux) => Some(BrowseBlocked::Robux),
                            Some(Spend::Money) => Some(BrowseBlocked::Money),
                            Some(Spend::Free) | None => None,
                        }
                    } else {
                        None
                    };
                    if let Some(why) = refused {
                        let refusal = env.CreateWebResourceResponse(
                            None,
                            403,
                            w!("Forbidden"),
                            w!("Content-Type: application/json"),
                        )?;
                        args.SetResponse(&refusal)?;
                        log::info!("Browse: refused {} {} ({why:?})", method, url.path());
                        let _ = app.emit("browse://blocked", why);
                    }
                    Ok(())
                }));
                let mut token = Default::default();
                core.add_WebResourceRequested(&handler, &mut token)
            })
        };
        if let Err(e) = r {
            log::warn!("Browse: the purchase lock couldn't be set up: {e}");
        }
    })?;
    Ok(())
}

#[cfg(not(windows))]
pub(super) fn purchase_guard_js(locked: bool) -> String {
    format!(
        r#"(() => {{
  const locked = {locked};
  const blocked = (method, url) => {{
    try {{
      const u = new URL(url, location.href);
      const h = u.hostname.toLowerCase(), p = u.pathname.toLowerCase(), m = (method || "GET").toUpperCase();
      if (h === "auth.roblox.com" && (p.endsWith("/logout") || p.includes("/logoutfromallsessions"))) return true;
      if (!locked) return false;
      if (h === "billing.roblox.com" && !p.endsWith("/gamecard/redeem") && !p.endsWith("/promocodes/redeem")) return true;
      if (m !== "POST" && m !== "PATCH") return false;
      if (h === "economy.roblox.com" && p.includes("/purchases/")) return true;
      if (h === "apis.roblox.com" && (p.includes("/purchase") || p.startsWith("/payments-gateway"))) return true;
      if (h === "trades.roblox.com" && (p.endsWith("/accept") || p.endsWith("/send") || p.endsWith("/counter"))) return true;
      if (h === "groups.roblox.com" && (p === "/v1/groups/create" || p.endsWith("/name") || p.includes("/payouts"))) return true;
      if (h === "auth.roblox.com" && p.endsWith("/username")) return true;
      if (h === "games.roblox.com" && p.startsWith("/v1/vip-servers/") && p.endsWith("/subscription")) return true;
    }} catch {{}}
    return false;
  }};
  const origFetch = window.fetch;
  window.fetch = function(input, init) {{
    const url = typeof input === "string" ? input : (input && input.url) || "";
    const method = (init && init.method) || (input && input.method) || "GET";
    if (blocked(method, url)) return Promise.resolve(new Response("{{}}", {{ status: 403 }}));
    return origFetch.apply(this, arguments);
  }};
  const origOpen = XMLHttpRequest.prototype.open;
  const origSend = XMLHttpRequest.prototype.send;
  XMLHttpRequest.prototype.open = function(m, u) {{ this.__roalt_m = m; this.__roalt_u = u; return origOpen.apply(this, arguments); }};
  XMLHttpRequest.prototype.send = function() {{
    if (blocked(this.__roalt_m, this.__roalt_u)) {{ this.abort(); return; }}
    return origSend.apply(this, arguments);
  }};
}})();"#,
        locked = if locked { "true" } else { "false" }
    )
}

#[cfg(target_os = "macos")]
pub(super) fn guard_purchases(wv: &Webview, _app: AppHandle, _me: i64) -> Result<()> {
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_foundation::NSString;
    use objc2_web_kit::{WKUserContentController, WKUserScript, WKUserScriptInjectionTime};
    let js = purchase_guard_js(LOCK.load(Ordering::Relaxed));
    wv.with_webview(move |pv| unsafe {
        let mtm = MainThreadMarker::new_unchecked();
        let ucc: &WKUserContentController = &*pv.controller().cast();
        let src = NSString::from_str(&js);
        let script = WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
            WKUserScript::alloc(mtm),
            &src,
            WKUserScriptInjectionTime::AtDocumentStart,
            false,
        );
        ucc.addUserScript(&script);
    })?;
    Ok(())
}

#[cfg(target_os = "linux")]
pub(super) fn guard_purchases(_wv: &Webview, _app: AppHandle, _me: i64) -> Result<()> {
    Ok(())
}

#[cfg(windows)]
unsafe fn read_stream(s: &windows::Win32::System::Com::IStream) -> Vec<u8> {
    use windows::Win32::System::Com::STREAM_SEEK_SET;
    let mut out = Vec::new();
    let mut buf = [0u8; 4096];
    unsafe {
        while out.len() < 64 * 1024 {
            let mut read = 0u32;
            if s.Read(buf.as_mut_ptr().cast(), buf.len() as u32, Some(&mut read)).is_err() || read == 0 {
                break;
            }
            out.extend_from_slice(&buf[..read as usize]);
        }
        let _ = s.Seek(0, STREAM_SEEK_SET, None);
    }
    out
}
