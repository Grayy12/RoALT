use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use reqwest::header::{COOKIE, HeaderMap, HeaderValue, ORIGIN, REFERER, RETRY_AFTER, SET_COOKIE};
use reqwest::{Method, StatusCode, Url};
use serde_json::Value;
use zeroize::Zeroizing;

use super::{Client, RateLimit, Window, endpoints};
use crate::commands::lock;
use crate::error::{AppError, Result};
use crate::model::Feature;
use crate::vault::Secret;

const MAX_ATTEMPTS: u32 = 3;
const CSRF: &str = "x-csrf-token";
const CHALLENGE: &str = "rblx-challenge-id";
const CHALLENGE_TYPE: &str = "rblx-challenge-type";
const MODERATED: &str = "User is moderated";

type Reply = (HeaderMap, Vec<u8>, Option<Secret>);

impl Client {
    pub async fn download(&self, url: &str, max: u64, mut progress: impl FnMut(u64, Option<u64>)) -> Result<Vec<u8>> {
        let http =
            self.http.as_ref().map_err(|e| AppError::Internal(tr!("HTTP client unavailable: {why}", why = e)))?;
        let (url, _) = self.target(url)?;
        crate::http::note(url.as_str(), Feature::Roblox);
        let mut resp = http.get(url).timeout(Duration::from_secs(300)).send().await.map_err(network)?;
        if !resp.status().is_success() {
            log::warn!("download: HTTP {}", resp.status().as_u16());
            return Err(AppError::Roblox(format!("download: HTTP {}", resp.status().as_u16())));
        }
        let too_big = || {
            log::warn!("download: over {max} bytes, refused");
            AppError::Roblox(format!("download over {} MB", max / 1_000_000))
        };
        let total = resp.content_length();
        if total.is_some_and(|t| t > max) {
            return Err(too_big());
        }
        let mut out = Vec::with_capacity(total.unwrap_or(0) as usize);
        while let Some(chunk) = resp.chunk().await.map_err(network)? {
            if (out.len() + chunk.len()) as u64 > max {
                return Err(too_big());
            }
            out.extend_from_slice(&chunk);
            progress(out.len() as u64, total);
        }
        Ok(out)
    }

    pub(super) async fn request(
        &self,
        method: Method,
        route: &'static str,
        url: &str,
        body: Option<&Value>,
        account_id: i64,
        cookie: Option<&Secret>,
    ) -> Result<Reply> {
        let account_id = if cookie.is_some() { account_id } else { 0 };
        let http =
            self.http.as_ref().map_err(|e| AppError::Internal(tr!("HTTP client unavailable: {why}", why = e)))?;
        let (url, web) = self.target(url)?;
        let (mut rotated, mut csrf_retried, mut attempts) = (None::<Secret>, false, 0);
        loop {
            self.wait_turn(route).await?;
            let current = rotated.as_ref().or(cookie);
            let mut req = http.request(method.clone(), url.clone());
            if let Some(current) = current {
                req = req.header(COOKIE, cookie_header(current)?);
            }
            if web {
                req = req.header(REFERER, endpoints::WWW).header(ORIGIN, endpoints::WEB_ORIGIN);
            }
            let token = lock(&self.csrf).get(&account_id).cloned();
            if (method != Method::GET || csrf_retried)
                && let Some(token) = token
            {
                req = req.header(CSRF, token);
            }
            if let Some(body) = body {
                req = req.json(body);
            }

            crate::http::note(url.as_str(), Feature::Roblox);
            let mut resp = req.send().await.map_err(network)?;
            let (status, headers) = (resp.status(), resp.headers().clone());
            let limits = RateLimit::parse(&headers);
            if let (Some(remaining), Some(reset)) = (limits.remaining, limits.reset_secs()) {
                self.set_window(route, remaining, reset);
            }
            if let Some(current) = current
                && let Some(new) = rotated_cookie(&headers).filter(|new| new.expose() != current.expose())
            {
                if account_id != 0 {
                    log::debug!("account {account_id}: cookie rotated by Roblox");
                    (self.on_rotate)(account_id, new.clone());
                }
                rotated = Some(new);
            }
            let mut bytes = Vec::new();
            while let Some(chunk) = resp.chunk().await.map_err(network)? {
                if bytes.len() + chunk.len() > MAX_BODY {
                    return Err(AppError::Roblox(tr!("Roblox's answer was too large.")));
                }
                bytes.extend_from_slice(&chunk);
            }

            if status.is_success() {
                return Ok((headers, bytes, rotated));
            }
            if status == StatusCode::TOO_MANY_REQUESTS {
                attempts += 1;
                let wait = limits.reset.or(limits.retry_after).unwrap_or(1 << (attempts - 1)).max(1);
                self.set_window(route, 0, wait);
                if attempts >= MAX_ATTEMPTS || wait > MAX_WAIT_SECS {
                    log::warn!("rate limited on {route} {attempts} times, giving up");
                    return Err(AppError::RateLimited(wait));
                }
                log::info!("rate limited on {route}, retrying in {wait} s");
                continue;
            }
            if status == StatusCode::FORBIDDEN
                && !csrf_retried
                && !headers.contains_key(CHALLENGE)
                && let Some(token) = headers.get(CSRF).and_then(|v| v.to_str().ok())
            {
                lock(&self.csrf).insert(account_id, token.to_owned());
                csrf_retried = true;
                continue;
            }
            if route == endpoints::SERVERS_PUBLIC
                && status == StatusCode::BAD_REQUEST
                && error_code(&bytes) == Some((7, 0))
            {
                return Err(AppError::Invalid(tr!(
                    "Pick an account to sort by Recommended or Best latency: Roblox only does that for a signed-in account."
                )));
            }
            let e = classify(status, &headers, &bytes);
            log::warn!("{route}: HTTP {status}, code {:?}: {e}", error_code(&bytes));
            if status == StatusCode::FORBIDDEN {
                let header = |name| headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or("-");
                log::warn!(
                    "{route}: 403 details: CSRF retried {csrf_retried}, x-csrf-token sent back {}, challenge {}, challenge type {}, message {:?}, content-type {}, server {}",
                    headers.contains_key(CSRF),
                    headers.contains_key(CHALLENGE),
                    header(CHALLENGE_TYPE),
                    error_message(&bytes),
                    header("content-type"),
                    header("server"),
                );
            }
            return Err(e);
        }
    }

    fn target(&self, url: &str) -> Result<(Url, bool)> {
        let bad = |e: url::ParseError| {
            log::error!("bad Roblox URL: {e}");
            AppError::Internal("bad Roblox URL".into())
        };
        let mut u = Url::parse(url).map_err(bad)?;
        let web = matches!(u.host_str(), Some("auth.roblox.com" | "apis.roblox.com" | "gamejoin.roblox.com"));
        if let Some(base) = &self.base {
            u = Url::parse(&format!("{base}{}", &u[url::Position::BeforePath..])).map_err(bad)?;
        }
        Ok((u, web))
    }

    pub(super) async fn wait_turn(&self, route: &'static str) -> Result<()> {
        loop {
            let wait = {
                let mut windows = lock(&self.windows);
                let now = Instant::now();
                match windows.get_mut(route) {
                    Some(w) if now < w.reset_at && w.remaining == 0 => w.reset_at - now,
                    Some(w) if now < w.reset_at => {
                        w.remaining -= 1;
                        return Ok(());
                    }
                    _ => return Ok(()),
                }
            };
            if wait.as_secs() > MAX_WAIT_SECS {
                return Err(AppError::RateLimited(wait.as_secs()));
            }
            tokio::time::sleep(wait).await;
        }
    }

    pub(super) fn set_window(&self, route: &'static str, remaining: u64, reset_secs: u64) {
        let reset_at = Instant::now() + Duration::from_secs(reset_secs.min(3600));
        lock(&self.windows).insert(route, Window { remaining, reset_at });
    }
}

const MAX_WAIT_SECS: u64 = 60;
const MAX_BODY: usize = 16 << 20;
const COOKIE_MARK: &str = "_|WARNING:-DO-NOT-SHARE-THIS.";

impl RateLimit {
    pub(super) fn parse(h: &HeaderMap) -> RateLimit {
        let get = |name: &str| h.get(name).and_then(|v| v.to_str().ok());
        RateLimit {
            window: get("x-ratelimit-limit").and_then(|v| v.split_once("w=")).and_then(|(_, w)| first_number(w)),
            remaining: get("x-ratelimit-remaining").and_then(first_number),
            reset: get("x-ratelimit-reset").and_then(first_number),
            retry_after: get(RETRY_AFTER.as_str()).and_then(first_number),
        }
    }

    pub(super) fn reset_secs(&self) -> Option<u64> {
        self.reset.or_else(|| {
            let w = self.window.filter(|&w| w > 0)?;
            let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
            Some(w - now % w)
        })
    }
}

fn first_number(v: &str) -> Option<u64> {
    v.split([',', ';']).next()?.trim().parse().ok()
}

pub(super) fn rotated_cookie(h: &HeaderMap) -> Option<Secret> {
    let parse = |v: &str| {
        let mut parts = v.split(';');
        let value = parts.next()?.trim().strip_prefix(".ROBLOSECURITY=")?.trim();
        let deleted = !value.starts_with(COOKIE_MARK)
            || value.len() > 8192
            || !value.bytes().all(|b| b.is_ascii_graphic())
            || parts.any(|a| {
                let a = a.trim().to_ascii_lowercase();
                a == "max-age=0" || a.starts_with("max-age=-") || (a.starts_with("expires=") && a.contains("1970"))
            });
        (!deleted).then(|| Secret::new(value))
    };
    h.get_all(SET_COOKIE).iter().filter_map(|v| v.to_str().ok()).filter_map(parse).next_back()
}

fn cookie_header(cookie: &Secret) -> Result<HeaderValue> {
    let raw = Zeroizing::new(format!(".ROBLOSECURITY={}", cookie.expose()));
    let mut v = HeaderValue::from_str(&raw).map_err(|_| {
        log::warn!("cookie has bytes not allowed in a header");
        AppError::CookieInvalid
    })?;
    v.set_sensitive(true);
    Ok(v)
}

pub(super) fn classify(status: StatusCode, headers: &HeaderMap, body: &[u8]) -> AppError {
    match status {
        StatusCode::UNAUTHORIZED if error_code(body) == Some((9002, 2)) => AppError::BoundSessionRequired,
        StatusCode::UNAUTHORIZED => AppError::CookieInvalid,
        StatusCode::FORBIDDEN
            if headers.contains_key(CHALLENGE) || error_message(body).is_some_and(|m| m == MODERATED) =>
        {
            AppError::Challenge
        }
        s => AppError::Roblox(format!("HTTP {}", s.as_u16())),
    }
}

pub(super) fn error_code(body: &[u8]) -> Option<(i64, i64)> {
    let v: Value = serde_json::from_slice(body).ok()?;
    let e = v.get("errors").and_then(|e| e.get(0)).unwrap_or(&v);
    Some((e.get("code")?.as_i64()?, e.get("subcode").and_then(Value::as_i64).unwrap_or(0)))
}

pub(super) fn error_message(body: &[u8]) -> Option<String> {
    let v: Value = serde_json::from_slice(body).ok()?;
    let e = v.get("errors").and_then(|e| e.get(0)).unwrap_or(&v);
    Some(e.get("message")?.as_str()?.to_owned())
}

fn network(e: reqwest::Error) -> AppError {
    let what = if e.is_timeout() {
        tr!("timed out")
    } else if e.is_connect() {
        tr!("could not connect")
    } else {
        tr!("connection failed")
    };
    let host = e.url().and_then(Url::host_str).map(str::to_owned);
    let e = e.without_url();
    let mut why = e.to_string();
    let mut src = std::error::Error::source(&e);
    while let Some(s) = src {
        why.push_str(&format!(": {s}"));
        src = s.source();
    }
    log::warn!("Roblox request to {} failed: {why}", host.as_deref().unwrap_or("?"));
    match host {
        Some(host) => AppError::Network(format!("{what} ({host})")),
        None => AppError::Network(what),
    }
}
