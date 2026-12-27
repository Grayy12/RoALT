use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use reqwest::Method;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::{AppHandle, Manager};
use tokio::sync::Notify;
use zeroize::Zeroizing;

use super::crypto::sha256_hex;
use super::{ControlSignal, effective_pc_name, emit_changed, is_official_relay, relay_identity, validate_relay_url};
use crate::App;
use crate::error::{AppError, Result};
use crate::model::{Feature, RemotePlan, RemotePlusPc, RemotePlusProblem, RemotePlusStatus, RemoteState, RemoteTier};
use crate::storage::Db;
use crate::vault::master::random_bytes;

const ON_SALE: bool = false;
const API: &str = "https://api.roalt.dev";
const KEY: &str = "remote_plus_key";
const PASS: &str = "remote_plus_pass";
const MAX_ANSWER: usize = 16 * 1024;
const TICK: Duration = Duration::from_secs(10 * 60);
const REFRESH_EVERY: Duration = Duration::from_secs(12 * 3600);
const RETRY_EVERY: Duration = Duration::from_secs(3600);
const CHECKOUT_POLL: Duration = Duration::from_secs(5);
const CHECKOUT_WAIT: Duration = Duration::from_secs(15 * 60);

const BASE62: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
const PREFIX: &str = "rplus_";
const LICENSE_LEN: usize = 22;
const SECRET_LEN: usize = 43;
const CHECK_LEN: usize = 6;

pub(crate) struct PlusKey(Zeroizing<String>);

impl PlusKey {
    fn new(license: &str, secret: &str) -> Self {
        let head = Zeroizing::new(format!("{PREFIX}{license}{secret}"));
        Self(Zeroizing::new(format!("{}{}", *head, checksum(&head))))
    }

    pub(crate) fn parse(raw: &str) -> Option<Self> {
        let key = raw.trim();
        let body = key.strip_prefix(PREFIX)?;
        if body.len() != LICENSE_LEN + SECRET_LEN + CHECK_LEN || !body.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return None;
        }
        let (head, check) = key.split_at(key.len() - CHECK_LEN);
        (checksum(head) == check).then(|| Self(Zeroizing::new(key.to_owned())))
    }

    pub(crate) fn text(&self) -> &str {
        &self.0
    }

    fn license(&self) -> &str {
        &self.0[PREFIX.len()..PREFIX.len() + LICENSE_LEN]
    }
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(u32::MAX, |crc, b| {
        (0..8).fold(crc ^ u32::from(*b), |c, _| if c & 1 == 1 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 })
    })
}

fn checksum(head: &str) -> String {
    let mut n = crc32(head.as_bytes()) as usize;
    let mut out = [b'0'; CHECK_LEN];
    for slot in out.iter_mut().rev() {
        *slot = BASE62[n % 62];
        n /= 62;
    }
    out.map(char::from).iter().collect()
}

fn random_secret() -> Zeroizing<String> {
    let mut out = Zeroizing::new(String::with_capacity(SECRET_LEN));
    while out.len() < SECRET_LEN {
        let missing = SECRET_LEN - out.len();
        let unbiased =
            random_bytes::<64>().into_iter().filter(|b| *b < 248).map(|b| char::from(BASE62[usize::from(b % 62)]));
        out.extend(unbiased.take(missing));
    }
    out
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pass {
    token: String,
    exp: i64,
    renews_at: Option<i64>,
    ends_at: Option<i64>,
}

#[derive(Debug, PartialEq, Eq)]
enum Fail {
    InvalidKey,
    NotPlus,
    PcLimit(Vec<RemotePlusPc>),
    NoSubscription,
    NotFound,
    TooMany,
    Down,
}

#[derive(Deserialize, Default)]
struct Refusal {
    #[serde(default)]
    pcs: Vec<RemotePlusPc>,
}

impl Fail {
    fn of(status: u16, body: &str) -> Self {
        match status {
            401 => Self::InvalidKey,
            402 => Self::NotPlus,
            404 => Self::NotFound,
            409 => match serde_json::from_str::<Refusal>(body).unwrap_or_default().pcs {
                pcs if pcs.is_empty() => Self::NoSubscription,
                pcs => Self::PcLimit(pcs),
            },
            429 => Self::TooMany,
            _ => Self::Down,
        }
    }
}

impl From<Fail> for AppError {
    fn from(why: Fail) -> Self {
        match why {
            Fail::InvalidKey => invalid_key(),
            Fail::NotPlus | Fail::NoSubscription => {
                Self::Invalid(tr!("This key has no active Remote Plus subscription."))
            }
            Fail::PcLimit(_) => Self::Invalid(tr!("This key is already in use on as many PCs as it allows.")),
            Fail::NotFound => Self::NotFound,
            Fail::TooMany => Self::Wait(tr!("Too many tries. Wait a minute and try again.")),
            Fail::Down => Self::Wait(tr!("Can't reach api.roalt.dev. Check your connection and try again.")),
        }
    }
}

fn invalid_key() -> AppError {
    AppError::Invalid(tr!("That key isn't valid. Check that you copied all of it."))
}

fn dev_api() -> Option<String> {
    if cfg!(debug_assertions) { std::env::var("ROALT_REMOTE_API").ok().filter(|v| !v.is_empty()) } else { None }
}

fn api() -> String {
    dev_api().unwrap_or_else(|| API.to_owned())
}

async fn call(method: Method, path: &str, key: Option<&PlusKey>, body: &Value) -> std::result::Result<String, Fail> {
    let url = format!("{}{path}", api());
    crate::http::note(&url, Feature::Remote);
    let client = crate::http::builder().https_only(dev_api().is_none()).build().map_err(|e| {
        log::warn!("remote plus: http client unavailable: {e}");
        Fail::Down
    })?;
    let mut req = client.request(method, url);
    if let Some(key) = key {
        req = req.bearer_auth(key.text());
    }
    if !body.is_null() {
        req = req.json(body);
    }
    let resp = req.send().await.map_err(|e| {
        log::info!("remote plus: unreachable: {}", e.without_url());
        Fail::Down
    })?;
    let status = resp.status();
    let text = crate::http::body("remote plus", resp, MAX_ANSWER).await;
    if !status.is_success() {
        log::info!("remote plus: answered HTTP {}", status.as_u16());
        return Err(Fail::of(status.as_u16(), text.as_deref().unwrap_or("")));
    }
    text.ok_or(Fail::Down)
}

async fn ask<T: DeserializeOwned>(path: &str, key: Option<&PlusKey>, body: &Value) -> std::result::Result<T, Fail> {
    let text = call(Method::POST, path, key, body).await?;
    serde_json::from_str(&text).map_err(|e| {
        log::info!("remote plus: unreadable answer: {e}");
        Fail::Down
    })
}

#[derive(Default)]
struct Live {
    problem: Option<RemotePlusProblem>,
    pcs: Vec<RemotePlusPc>,
    tried: Option<Instant>,
    checkout_until: Option<Instant>,
}

impl Live {
    fn waiting(&self, now: Instant) -> bool {
        self.checkout_until.is_some_and(|until| now < until)
    }

    fn due(&self, now: Instant) -> bool {
        let every = match self.problem {
            _ if self.waiting(now) => CHECKOUT_POLL,
            Some(_) => RETRY_EVERY,
            None => REFRESH_EVERY,
        };
        self.tried.is_none_or(|at| now.saturating_duration_since(at) >= every)
    }
}

#[derive(Default)]
pub struct Plus {
    live: Mutex<Live>,
    asking: tokio::sync::Mutex<()>,
    wake: Notify,
}

impl Plus {
    fn live(&self) -> MutexGuard<'_, Live> {
        self.live.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn retry_now(&self) {
        self.live().tried = None;
        self.wake.notify_one();
    }
}

pub(super) fn on_paid_relay(relay_url: &str) -> bool {
    (ON_SALE && is_official_relay(relay_url)) || dev_api().is_some()
}

pub(super) fn unlocked(plan: Option<RemotePlan>) -> bool {
    plan.is_none_or(|p| p.tier != RemoteTier::Free)
}

pub(super) fn plan_of(relay_text: &Value) -> Option<RemotePlan> {
    let tier = RemoteTier::deserialize(relay_text.get("tier")?).ok()?;
    Some(RemotePlan { tier, until: relay_text.get("until").and_then(Value::as_i64) })
}

pub(super) fn token(app: &AppHandle) -> Option<String> {
    pass(&app.state::<App>().db).map(|p| p.token)
}

fn pass(db: &Db) -> Option<Pass> {
    serde_json::from_str(&db.setting_value(PASS).ok().flatten()?).ok()
}

fn keep_pass(db: &Db, pass: Option<&Pass>) -> Result<()> {
    let json = pass.map(serde_json::to_string).transpose().map_err(|e| AppError::Internal(e.to_string()))?;
    db.set_setting_value(PASS, json.as_deref())
}

pub(crate) fn stored_key(db: &Db) -> Result<Option<PlusKey>> {
    Ok(db.setting_value(KEY)?.and_then(|raw| PlusKey::parse(&raw)))
}

pub(crate) fn restore_key(app: &AppHandle, raw: &str) -> Result<()> {
    let s = app.state::<App>();
    if let Some(key) = PlusKey::parse(raw)
        && stored_key(&s.db)?.is_none()
    {
        s.db.set_setting_value(KEY, Some(key.text()))?;
        s.remote.plus.retry_now();
        emit_changed(app);
    }
    Ok(())
}

fn relay_url(s: &App) -> Result<String> {
    validate_relay_url(&s.db.settings()?.remote.relay_url)
}

async fn fetch_pass(s: &App, key: &PlusKey) -> Result<std::result::Result<Pass, Fail>> {
    let pc_id = relay_identity(s, &relay_url(s)?)?.pc_id;
    let label = effective_pc_name(&s.db.settings()?.remote);
    Ok(ask("/v1/remote/token", Some(key), &json!({ "pcId": pc_id, "label": label })).await)
}

fn settle(app: &AppHandle, outcome: std::result::Result<Pass, Fail>) -> Result<()> {
    let s = app.state::<App>();
    let waiting = s.remote.plus.live().waiting(Instant::now());
    let (problem, pcs) = match outcome {
        Ok(pass) => {
            keep_pass(&s.db, Some(&pass))?;
            s.remote.send_ctrl(ControlSignal::PlusToken);
            s.remote.plus.live().checkout_until = None;
            (None, Vec::new())
        }
        Err(Fail::Down | Fail::TooMany | Fail::NotFound | Fail::NoSubscription) => {
            (Some(RemotePlusProblem::Unreachable), Vec::new())
        }
        Err(refused) => {
            keep_pass(&s.db, None)?;
            match refused {
                Fail::PcLimit(pcs) => (Some(RemotePlusProblem::PcLimit), pcs),
                Fail::NotPlus => ((!waiting).then_some(RemotePlusProblem::NotPaid), Vec::new()),
                _ => (Some(RemotePlusProblem::InvalidKey), Vec::new()),
            }
        }
    };
    {
        let mut live = s.remote.plus.live();
        live.problem = problem;
        live.pcs = pcs;
        live.tried = Some(Instant::now());
    }
    emit_changed(app);
    Ok(())
}

pub async fn refresh(app: &AppHandle) -> Result<()> {
    let s = app.state::<App>();
    let _one = s.remote.plus.asking.lock().await;
    let Some(key) = stored_key(&s.db)? else { return Ok(()) };
    let outcome = fetch_pass(&s, &key).await?;
    settle(app, outcome)
}

pub fn spawn(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let s = app.state::<App>();
        loop {
            let polling = s.remote.plus.live().waiting(Instant::now());
            let due = s.remote.plus.live().due(Instant::now());
            if due
                && (polling || refreshes_itself(&s))
                && let Err(e) = refresh(&app).await
            {
                log::warn!("remote plus: could not refresh: {e}");
                s.remote.plus.live().tried = Some(Instant::now());
            }
            let waiting = s.remote.plus.live().waiting(Instant::now());
            if polling && !waiting {
                emit_changed(&app);
            }
            tokio::select! {
                () = tokio::time::sleep(if waiting { CHECKOUT_POLL } else { TICK }) => {}
                () = s.remote.plus.wake.notified() => {}
            }
        }
    });
}

fn refreshes_itself(s: &App) -> bool {
    s.db.settings().is_ok_and(|v| v.remote.enabled)
        && relay_url(s).is_ok_and(|url| on_paid_relay(&url))
        && stored_key(&s.db).is_ok_and(|key| key.is_some())
}

pub(super) fn connected(app: &AppHandle, plan: Option<RemotePlan>) {
    let s = app.state::<App>();
    let without_plus = plan.is_some_and(|p| p.tier != RemoteTier::Plus);
    let tried_long_ago = s.remote.plus.live().tried.is_some_and(|at| at.elapsed() >= TICK);
    if without_plus && tried_long_ago {
        s.remote.plus.retry_now();
    }
}

#[derive(Deserialize)]
struct Created {
    license: String,
}

async fn new_key(s: &App) -> Result<PlusKey> {
    let secret = random_secret();
    let made: Created = ask("/v1/remote/licenses", None, &json!({ "secretHash": sha256_hex(&secret) })).await?;
    let key = PlusKey::parse(PlusKey::new(&made.license, &secret).text()).ok_or(Fail::Down)?;
    s.db.set_setting_value(KEY, Some(key.text()))?;
    Ok(key)
}

fn open_page(app: &AppHandle, url: &str) -> Result<()> {
    use tauri_plugin_opener::OpenerExt;
    app.opener().open_url(url, None::<&str>).map_err(|e| AppError::Internal(e.to_string()))
}

pub async fn buy(app: &AppHandle) -> Result<()> {
    let s = app.state::<App>();
    {
        let _one = s.remote.plus.asking.lock().await;
        let key = match stored_key(&s.db)? {
            None => new_key(&s).await?,
            Some(key) => match fetch_pass(&s, &key).await? {
                Err(Fail::NotPlus) => key,
                Err(Fail::InvalidKey) => new_key(&s).await?,
                Err(why @ (Fail::Down | Fail::TooMany | Fail::NotFound | Fail::NoSubscription)) => {
                    return Err(why.into());
                }
                already => return settle(app, already),
            },
        };
        open_page(app, &format!("{}/remote/#l={}", api(), key.license()))?;
        let mut live = s.remote.plus.live();
        live.problem = None;
        live.checkout_until = Some(Instant::now() + CHECKOUT_WAIT);
        live.tried = Some(Instant::now());
    }
    s.remote.plus.wake.notify_one();
    emit_changed(app);
    Ok(())
}

pub async fn enter(app: &AppHandle, raw: &str) -> Result<()> {
    let key = PlusKey::parse(raw).ok_or_else(invalid_key)?;
    let s = app.state::<App>();
    let _one = s.remote.plus.asking.lock().await;
    match fetch_pass(&s, &key).await? {
        outcome @ (Ok(_) | Err(Fail::PcLimit(_))) => {
            s.db.set_setting_value(KEY, Some(key.text()))?;
            settle(app, outcome)
        }
        Err(why) => Err(why.into()),
    }
}

pub fn show(app: &AppHandle) -> Result<String> {
    let s = app.state::<App>();
    crate::commands::unlocked(&s)?;
    Ok(stored_key(&s.db)?.ok_or(AppError::NotFound)?.text().to_owned())
}

#[derive(Deserialize)]
struct Portal {
    url: String,
}

pub async fn billing(app: &AppHandle) -> Result<()> {
    let key = stored_key(&app.state::<App>().db)?.ok_or(AppError::NotFound)?;
    let portal: Portal = ask("/v1/remote/billing", Some(&key), &Value::Null).await?;
    if !is_paddle(&portal.url) {
        return Err(Fail::Down.into());
    }
    open_page(app, &portal.url)
}

fn is_paddle(url: &str) -> bool {
    url::Url::parse(url)
        .is_ok_and(|u| u.scheme() == "https" && u.host_str().is_some_and(|h| h.ends_with(".paddle.com")))
}

pub async fn release(app: &AppHandle, pc_id: &str) -> Result<()> {
    let pc_id = uuid::Uuid::parse_str(pc_id).map_err(|_| AppError::NotFound)?;
    let s = app.state::<App>();
    let this_pc = relay_identity(&s, &relay_url(&s)?)?.pc_id == pc_id;
    {
        let _one = s.remote.plus.asking.lock().await;
        let key = stored_key(&s.db)?.ok_or(AppError::NotFound)?;
        match call(Method::DELETE, &format!("/v1/remote/pcs/{pc_id}"), Some(&key), &Value::Null).await {
            Ok(_) | Err(Fail::NotFound) => {}
            Err(Fail::InvalidKey) if this_pc => {}
            Err(why) => return Err(why.into()),
        }
        if this_pc {
            s.db.set_setting_value(KEY, None)?;
            keep_pass(&s.db, None)?;
            *s.remote.plus.live() = Live::default();
        }
    }
    if this_pc {
        s.remote.send_ctrl(ControlSignal::Reconnect);
        emit_changed(app);
        return Ok(());
    }
    refresh(app).await
}

pub(super) fn status(
    s: &App,
    relay_url: &str,
    state: RemoteState,
    plan: Option<RemotePlan>,
) -> Result<Option<RemotePlusStatus>> {
    let relay_sells_nothing = state == RemoteState::Connected && plan.is_none();
    if !on_paid_relay(relay_url) || relay_sells_nothing {
        return Ok(None);
    }
    let pass = pass(&s.db);
    let has_key = stored_key(&s.db)?.is_some();
    let live = s.remote.plus.live();
    Ok(Some(RemotePlusStatus {
        plan,
        has_key,
        paid: pass.as_ref().is_some_and(|p| p.exp.saturating_mul(1000) > crate::commands::now_ms()),
        renews_at: pass.as_ref().and_then(|p| p.renews_at),
        ends_at: pass.as_ref().and_then(|p| p.ends_at),
        problem: live.problem,
        pcs: live.pcs.clone(),
        waiting: live.waiting(Instant::now()),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FROM_THE_SERVER: &str = "rplus_0123456789ABCDEFGHIJKLabcdefghijklmnopqrstuvwxyz0123456789ABCDEFG1FAAT1";

    #[test]
    fn keys_match_the_license_service() {
        let key = PlusKey::new("0123456789ABCDEFGHIJKL", "abcdefghijklmnopqrstuvwxyz0123456789ABCDEFG");
        assert_eq!(key.text(), FROM_THE_SERVER);
        let read = PlusKey::parse(&format!("  {FROM_THE_SERVER}\n")).unwrap();
        assert_eq!(read.license(), "0123456789ABCDEFGHIJKL");
    }

    #[test]
    fn a_mistyped_key_is_refused_here() {
        let typo = FROM_THE_SERVER.replace("GHI", "GHJ");
        let foreign = FROM_THE_SERVER.replace("rplus_", "roalt_");
        for bad in [
            "",
            "rplus_",
            "ключ",
            &typo,
            &foreign,
            &FROM_THE_SERVER[..76],
            &format!("{FROM_THE_SERVER}1"),
            &format!("rplus_1{}", "é".repeat(35)),
        ] {
            assert!(PlusKey::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn a_new_secret_makes_a_key_that_parses() {
        let secret = random_secret();
        assert_eq!(secret.len(), SECRET_LEN);
        assert!(PlusKey::parse(PlusKey::new("0123456789ABCDEFGHIJKL", &secret).text()).is_some());
        assert_ne!(*secret, *random_secret());
    }

    #[test]
    fn a_relay_that_names_no_tier_unlocks_everything() {
        let ready = |extra: Value| {
            let mut text = json!({ "t": "pc_ready", "pcId": "x" });
            text.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            plan_of(&text)
        };
        assert!(unlocked(ready(json!({}))));
        assert!(unlocked(ready(json!({ "tier": "something-new" }))));
        assert!(!unlocked(ready(json!({ "tier": "free" }))));
        assert_eq!(
            ready(json!({ "tier": "grace", "until": 5 })),
            Some(RemotePlan { tier: RemoteTier::Grace, until: Some(5) })
        );
        assert!(unlocked(ready(json!({ "tier": "grace", "until": 5 }))));
        assert!(unlocked(ready(json!({ "tier": "plus" }))));
    }

    #[test]
    fn refusals_are_told_apart() {
        let full = r#"{"error":"pc_limit","pcs":[{"pcId":"a","label":"Desk","lastSeen":7}]}"#;
        assert_eq!(
            Fail::of(409, full),
            Fail::PcLimit(vec![RemotePlusPc { pc_id: "a".into(), label: "Desk".into(), last_seen: 7 }])
        );
        assert_eq!(Fail::of(409, r#"{"error":"no_subscription"}"#), Fail::NoSubscription);
        assert_eq!(Fail::of(401, ""), Fail::InvalidKey);
        assert_eq!(Fail::of(402, ""), Fail::NotPlus);
        assert_eq!(Fail::of(503, "<html>"), Fail::Down);
    }

    #[test]
    fn refreshes_twice_a_day_and_sooner_after_a_problem() {
        let start = Instant::now();
        let now = start + REFRESH_EVERY;
        let tried = |ago: Duration, problem, checkout_until| Live {
            tried: Some(now - ago),
            problem,
            checkout_until,
            ..Live::default()
        };
        assert!(Live::default().due(now));
        assert!(!tried(RETRY_EVERY, None, None).due(now));
        assert!(tried(REFRESH_EVERY, None, None).due(now));
        assert!(tried(RETRY_EVERY, Some(RemotePlusProblem::Unreachable), None).due(now));
        assert!(tried(CHECKOUT_POLL, None, Some(now + CHECKOUT_POLL)).due(now));
        assert!(!tried(CHECKOUT_POLL, None, Some(now)).due(now), "the checkout wait is over");
    }

    #[test]
    fn only_paddles_own_pages_open_for_billing() {
        assert!(is_paddle("https://customer-portal.paddle.com/cpl_1?token=x"));
        for bad in [
            "http://customer-portal.paddle.com/",
            "https://paddle.com.evil.example/",
            "https://evilpaddle.com/",
            "file:///c:/x.exe",
        ] {
            assert!(!is_paddle(bad), "{bad}");
        }
    }
}
