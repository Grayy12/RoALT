mod accounts;
pub mod endpoints;
mod games;
mod images;
mod players;
mod servers;
#[cfg(test)]
mod tests;
mod transport;
pub mod types;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use reqwest::Method;
use reqwest::header::{ACCEPT, HeaderMap, HeaderValue};
use serde::de::DeserializeOwned;
use serde_json::Value;
use types::Listed;

use crate::error::{AppError, Result};
use crate::launcher::update;
use crate::vault::Secret;

pub use accounts::standing_of;
pub use players::is_private_inventory;

pub type RotationSink = Arc<dyn Fn(i64, Secret) + Send + Sync>;

const USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Safari/537.36";

struct Window {
    remaining: u64,
    reset_at: Instant,
}

pub struct Client {
    http: std::result::Result<reqwest::Client, String>,
    on_rotate: RotationSink,
    base: Option<String>,
    csrf: Mutex<HashMap<i64, String>>,
    windows: Mutex<HashMap<&'static str, Window>>,
}

impl Client {
    pub fn new(on_rotate: RotationSink) -> Client {
        Client::with_base(on_rotate, None)
    }

    fn with_base(on_rotate: RotationSink, base: Option<String>) -> Client {
        let accept = HeaderValue::from_static("application/json, text/plain, */*");
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .default_headers(HeaderMap::from_iter([(ACCEPT, accept)]))
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(20))
            .pool_max_idle_per_host(8)
            .pool_idle_timeout(Duration::from_secs(90))
            .tcp_nodelay(true)
            .http2_keep_alive_interval(Duration::from_secs(30))
            .http2_keep_alive_while_idle(true)
            .build()
            .map_err(|e| e.without_url().to_string())
            .inspect_err(|e| log::error!("Roblox http client unavailable: {e}"));
        Client { http, on_rotate, base, csrf: Mutex::default(), windows: Mutex::default() }
    }

    async fn get<T: DeserializeOwned>(
        &self,
        route: &'static str,
        url: &str,
        account_id: i64,
        cookie: Option<&Secret>,
    ) -> Result<T> {
        let (_, body, _) = self.request(Method::GET, route, url, None, account_id, cookie).await?;
        json(&body)
    }

    pub async fn client_version(&self) -> Result<String> {
        Ok(self.client_version_and_upload().await?.0)
    }

    pub async fn client_version_and_upload(&self) -> Result<(String, String)> {
        let route = endpoints::CLIENT_VERSION;
        let (_, body, _) = self.request(Method::GET, route, route, None, 0, None).await?;
        Ok((client_version_of(&body)?, version_field(&body, "clientVersionUpload", update::is_version)?))
    }

    pub async fn client_version_on(&self, channel: &str) -> Result<String> {
        let url = format!("{}/channel/{channel}", endpoints::CLIENT_VERSION);
        let (_, body, _) = self.request(Method::GET, endpoints::CLIENT_VERSION, &url, None, 0, None).await?;
        client_version_of(&body)
    }
}

#[derive(Debug, Default, PartialEq)]
struct RateLimit {
    window: Option<u64>,
    remaining: Option<u64>,
    reset: Option<u64>,
    retry_after: Option<u64>,
}

fn client_version_of(body: &[u8]) -> Result<String> {
    let name = if cfg!(target_os = "macos") { "version" } else { "clientVersionUpload" };
    version_field(body, name, update::is_live_version)
}

fn version_field(body: &[u8], name: &str, valid: fn(&str) -> bool) -> Result<String> {
    let v: String = field(json(body)?, name)?;
    if valid(&v) {
        Ok(v)
    } else {
        log::debug!("client version: unexpected {name} {:?}", v.chars().take(64).collect::<String>());
        Err(unreadable())
    }
}

fn json<T: DeserializeOwned>(body: &[u8]) -> Result<T> {
    serde_json::from_slice(body).map_err(|e| {
        log::warn!("unreadable Roblox answer: {:?} error at line {} column {}", e.classify(), e.line(), e.column());
        unreadable()
    })
}

fn field<T: DeserializeOwned>(mut v: Value, name: &str) -> Result<T> {
    serde_json::from_value(v.get_mut(name).map(Value::take).unwrap_or_default()).map_err(|e| {
        log::warn!("unreadable Roblox answer: field \"{name}\" is missing or {:?}", e.classify());
        unreadable()
    })
}

fn unreadable() -> AppError {
    AppError::Roblox("unreadable response".into())
}

fn valid_ids(ids: &[i64]) -> Vec<i64> {
    let mut ids: Vec<i64> = ids.iter().copied().filter(|&id| id > 0).collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

fn csv(ids: &[i64]) -> String {
    ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
}

fn with_cursor(mut url: String, cursor: Option<String>) -> String {
    if let Some(c) = cursor {
        url.push_str("&cursor=");
        url.push_str(&crate::launcher::uri::encode(&c));
    }
    url
}

async fn paged<T, F, Fut>(what: &str, max: usize, gap: Duration, mut page: F) -> Result<Listed<T>>
where
    F: FnMut(Option<String>) -> Fut,
    Fut: std::future::Future<Output = Result<(Vec<T>, Option<String>)>>,
{
    let mut out = Listed { items: Vec::new(), more: false, complete: true };
    let mut cursor = None;
    for n in 0..max {
        if n > 0 && !gap.is_zero() {
            tokio::time::sleep(gap).await;
        }
        match page(cursor.take()).await {
            Ok((rows, next)) => {
                out.items.extend(rows);
                match next.filter(|c| !c.is_empty()) {
                    Some(c) => cursor = Some(c),
                    None => return Ok(out),
                }
            }
            Err(e) if n == 0 => return Err(e),
            Err(e) => {
                log::info!("{what}: page {} failed, keeping the {} read: {e}", n + 1, out.items.len());
                out.more = true;
                out.complete = false;
                return Ok(out);
            }
        }
    }
    log::info!("{what}: stopped at {max} pages");
    out.more = true;
    Ok(out)
}
