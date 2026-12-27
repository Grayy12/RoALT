#[cfg(test)]
mod tests;

use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
#[cfg(not(target_os = "linux"))]
use std::process::Command;
use std::process::Stdio;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{Signature, VerifyingKey};
use reqwest::Url;
use reqwest::header::ACCEPT;
use reqwest::redirect::Policy;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager};

use crate::App;
use crate::commands::{blocking, lock};
use crate::error::{AppError, Result};
use crate::launcher::update::TempDir;
use crate::model::{AppUpdate, CopyCheck, CopyState, Feature};

pub const UPDATE_EVENT: &str = "app://update";
const CURRENT: &str = env!("CARGO_PKG_VERSION");
const DEV: bool = option_env!("ROALT_DEV").is_some();
const LATEST: &str = "https://api.github.com/repos/inspectsoftware/RoALT/releases/latest";
const TAGGED: &str = "https://api.github.com/repos/inspectsoftware/RoALT/releases/tags/v";
const SUMS: &str = "SHA256SUMS.txt";
#[cfg(windows)]
const APP_EXE: &str = "RoALT.exe";
#[cfg(target_os = "macos")]
const APP_EXE: &str = "RoALT-macos";
#[cfg(target_os = "linux")]
const APP_EXE: &str = "RoALT-linux";
const MAX_SUMS: u64 = 16_000;
const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
const MAX_JSON: u64 = 1_000_000;
const MAX_INSTALLER: u64 = 200_000_000;
const MAX_SIG: u64 = 4_096;
const ASSET_HOSTS: [&str; 3] = ["github.com", "objects.githubusercontent.com", "release-assets.githubusercontent.com"];
const TEMP_PREFIX: &str = "roalt-update-";
#[cfg(any(target_os = "linux", test))]
const NEW_BUILD_GLIBC: (u32, u32) = (2, 39);
#[cfg(windows)]
const INSTALLER_ARGS: [&str; 5] = ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/CLOSEAPPLICATIONS", "/RELAUNCH"];
const QA_PUBLIC_KEY: &str = "262c0997744fcd434fd7e863db15d1f28b42ce18d9c877f393a0a70255d7b7d74e12a05c1f0ff7457b64b8c5e8ad8087eb79a1e3509f1a57b5d99f1af8cac8c3";
const PUBLIC_KEY: &str = "75e2530761806230914528bcedce3565121808e8576bf27eb82864485f7e5cc3031aecb007e08d37cb04bd67809c9b06c901ce058794e536ea6b71a406908623";

fn asset_name(version: &str) -> String {
    #[cfg(windows)]
    {
        format!("RoALT-Setup-{version}.exe")
    }
    #[cfg(target_os = "macos")]
    {
        format!("RoALT-{version}-macos-universal.app.tar.gz")
    }
    #[cfg(target_os = "linux")]
    {
        format!("RoALT-{version}-linux-x86_64.AppImage")
    }
}

fn asset_names(version: &str) -> Vec<String> {
    #[cfg(target_os = "linux")]
    return appimage_names(version, glibc());
    #[cfg(not(target_os = "linux"))]
    vec![asset_name(version)]
}

#[cfg(any(target_os = "linux", test))]
fn appimage_names(version: &str, glibc: Option<(u32, u32)>) -> Vec<String> {
    let runs_new_build = glibc.is_some_and(|has| has >= NEW_BUILD_GLIBC);
    let build = |arch| format!("RoALT-{version}-linux-{arch}.AppImage");
    runs_new_build.then(|| build("x64")).into_iter().chain([build("x86_64")]).collect()
}

#[cfg(any(target_os = "linux", test))]
fn glibc_version(text: &str) -> Option<(u32, u32)> {
    let mut parts = text.split('.').map(|p| p.parse().ok());
    Some((parts.next()??, parts.next()??))
}

#[cfg(target_os = "linux")]
fn glibc() -> Option<(u32, u32)> {
    let version = unsafe { std::ffi::CStr::from_ptr(libc::gnu_get_libc_version()) };
    version.to_str().ok().and_then(glibc_version)
}

#[derive(Default)]
pub struct SelfUpdater {
    available: Mutex<Option<String>>,
    installing: AtomicBool,
}

impl SelfUpdater {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn installing(&self) -> bool {
        self.installing.load(Ordering::SeqCst)
    }
}

#[derive(Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub file: String,
    pub exe: String,
    pub sig: String,
}

#[derive(Debug, PartialEq)]
pub enum Offer {
    Stable(Release),
    Qa(crate::qa::Build),
}

impl Offer {
    fn version(&self) -> &str {
        match self {
            Offer::Stable(r) => &r.version,
            Offer::Qa(b) => &b.version,
        }
    }

    fn file(&self) -> String {
        match self {
            Offer::Stable(r) => r.file.clone(),
            Offer::Qa(b) => asset_name(&b.version),
        }
    }

    fn key(&self) -> [u8; 64] {
        hex_key(match self {
            Offer::Stable(_) => PUBLIC_KEY,
            Offer::Qa(_) => QA_PUBLIC_KEY,
        })
    }
}

#[derive(Deserialize)]
struct Latest {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

fn version_key(s: &str) -> Option<(u64, u64, u64, bool, u64)> {
    let (core, pre) = match s.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (s, None),
    };
    if pre.is_some_and(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')) {
        return None;
    }
    let num = |p: &str| {
        (!p.is_empty() && p.len() <= 9 && p.bytes().all(|b| b.is_ascii_digit()) && (p == "0" || !p.starts_with('0')))
            .then(|| p.parse().ok())
            .flatten()
    };
    let qa = pre.and_then(|p| p.strip_prefix("qa.")).and_then(num).unwrap_or(0);
    let mut parts = core.split('.');
    let key = (num(parts.next()?)?, num(parts.next()?)?, num(parts.next()?)?, pre.is_none(), qa);
    parts.next().is_none().then_some(key)
}

fn newer_qa(current: &str, version: &str) -> bool {
    let is_qa = version.split_once("-qa.").is_some_and(|(_, n)| n.bytes().all(|b| b.is_ascii_digit()));
    is_qa && version_key(version).zip(version_key(current)).is_some_and(|(new, now)| new.4 > 0 && new > now)
}

fn best(current: &str, stable: Option<Release>, qa: Option<crate::qa::Build>) -> Option<Offer> {
    let qa = qa.filter(|b| newer_qa(current, &b.version) && b.size <= crate::qa::MAX_INSTALLER).map(Offer::Qa);
    match (stable.map(Offer::Stable), qa) {
        (Some(s), Some(q)) => Some(if version_key(q.version()) > version_key(s.version()) { q } else { s }),
        (s, q) => s.or(q),
    }
}

pub(crate) fn newer_than_this(version: &str) -> bool {
    version_key(version).zip(version_key(CURRENT)).is_some_and(|(v, now)| v > now)
}

pub fn newer(current: &str, tag: &str) -> Option<String> {
    let v = tag.strip_prefix('v')?;
    let new = version_key(v).filter(|k| k.3)?;
    (new > version_key(current)?).then(|| v.to_owned())
}

pub(crate) fn allowed(url: &Url, hosts: &[&str]) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.host_str().is_some_and(|h| hosts.contains(&h))
}

pub fn pick(body: &[u8], current: &str) -> Result<Option<Release>> {
    let l: Latest = serde_json::from_slice(body).map_err(|e| {
        log::debug!("update: GitHub answer unreadable: {e}");
        failed(tr!("GitHub's answer couldn't be read."))
    })?;
    let Some(version) = newer(current, &l.tag_name).filter(|_| !l.draft && !l.prerelease) else {
        return Ok(None);
    };
    let url = |name: String| {
        l.assets.iter().find(|a| a.name == name).map(|a| a.browser_download_url.clone()).filter(|u| {
            let ok = Url::parse(u).is_ok_and(|u| allowed(&u, &ASSET_HOSTS[..1]));
            if !ok {
                log::debug!("update: asset {name} has a URL that isn't allowed");
            }
            ok
        })
    };
    let names = asset_names(&version);
    if !cfg!(windows) && l.assets.iter().all(|a| !names.contains(&a.name)) {
        log::info!("update: RoALT {version} has no build for this system");
        return Ok(None);
    }
    let signed = names.into_iter().find_map(|file| Some((url(file.clone())?, url(format!("{file}.sig"))?, file)));
    match signed {
        Some((exe, sig, file)) => Ok(Some(Release { version, file, exe, sig })),
        None => Err(failed(tr!(
            "RoALT {version} is out, but without a signed installer. Get it from GitHub Releases.",
            version = version
        ))),
    }
}

fn sums_url(body: &[u8]) -> Result<Option<String>> {
    let l: Latest = serde_json::from_slice(body).map_err(|e| {
        log::debug!("verify: GitHub answer unreadable: {e}");
        failed(tr!("GitHub's answer couldn't be read."))
    })?;
    Ok(l.assets
        .into_iter()
        .find(|a| a.name == SUMS)
        .map(|a| a.browser_download_url)
        .filter(|u| Url::parse(u).is_ok_and(|u| allowed(&u, &ASSET_HOSTS[..1]))))
}

fn listed_hashes(sums: &str, name: &str) -> Vec<String> {
    sums.lines()
        .filter_map(|l| {
            let (hash, file) = l.trim().split_once(char::is_whitespace)?;
            let file = file.trim_start().trim_start_matches('*');
            (file.eq_ignore_ascii_case(name) && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
                .then(|| hash.to_ascii_lowercase())
        })
        .collect()
}

async fn published_hashes() -> Result<Vec<String>> {
    let http = http()?;
    let body =
        get(&http, &format!("{TAGGED}{CURRENT}"), "application/vnd.github+json", MAX_JSON, Duration::from_secs(20))
            .await?;
    let Some(url) = sums_url(&body)? else { return Ok(Vec::new()) };
    let sums = get(&http, &url, "application/octet-stream", MAX_SUMS, Duration::from_secs(20)).await?;
    Ok(listed_hashes(&String::from_utf8_lossy(&sums), APP_EXE))
}

pub async fn verify_copy(online: bool) -> Result<CopyCheck> {
    let exe = std::env::current_exe()?;
    let sha256 = blocking(move || -> Result<String> {
        let mut h = Sha256::new();
        std::io::copy(&mut File::open(exe)?, &mut h)?;
        Ok(hex::encode(h.finalize()))
    })
    .await??;
    let state = if DEV || crate::qa::BUILD {
        Some(CopyState::Dev)
    } else if online {
        let listed = published_hashes().await?;
        Some(match listed.contains(&sha256) {
            true => CopyState::Match,
            false if listed.is_empty() => CopyState::Unlisted,
            false => CopyState::Mismatch,
        })
    } else {
        None
    };
    Ok(CopyCheck { sha256, version: CURRENT.into(), state })
}

fn base64(text: &str) -> Option<Vec<u8>> {
    let s = text.trim().as_bytes();
    if !s.len().is_multiple_of(4) {
        return None;
    }
    let val = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let last = s.len() / 4;
    for (i, chunk) in s.chunks(4).enumerate() {
        let pad = chunk.iter().rev().take_while(|&&c| c == b'=').count();
        if pad > 2 || (pad > 0 && i + 1 != last) {
            return None;
        }
        let mut n = 0u32;
        for &c in &chunk[..4 - pad] {
            n = n << 6 | u32::from(val(c)?);
        }
        n <<= 6 * pad as u32;
        out.extend_from_slice(&n.to_be_bytes()[1..4 - pad]);
    }
    Some(out)
}

pub(crate) fn hex_key(hex: &str) -> [u8; 64] {
    let mut k = [0; 64];
    hex::decode_to_slice(hex, &mut k).expect("a key is 64 bytes of hex");
    k
}

pub(crate) fn verify(public: &[u8; 64], data: &[u8], sig: &[u8]) -> bool {
    let Ok(sig) = Signature::from_slice(sig) else { return false };
    let mut sec1 = [0u8; 65];
    sec1[0] = 0x04;
    sec1[1..].copy_from_slice(public);
    let Ok(vk) = VerifyingKey::from_sec1_bytes(&sec1) else { return false };
    vk.verify(data, &sig).is_ok()
}

fn signed_prefix(file: &str) -> Vec<u8> {
    format!("{file}\n").into_bytes()
}

fn write_verified(path: &Path, file: &str, bytes: &[u8], sig: &[u8], key: &[u8; 64]) -> Result<File> {
    File::create_new(path)?.write_all(bytes)?;
    let mut pinned = crate::platform::open_pinned_read(path)?;
    let mut signed = signed_prefix(file);
    signed.reserve(bytes.len());
    pinned.read_to_end(&mut signed)?;
    if !verify(key, &signed, sig) {
        return Err(AppError::Invalid(tr!(
            "The downloaded RoALT installer was not run: its signature didn't check out."
        )));
    }
    Ok(pinned)
}

fn failed(why: String) -> AppError {
    AppError::Internal(why)
}

fn network(e: reqwest::Error) -> AppError {
    let e = e.without_url();
    log::warn!("update: GitHub request failed: {e}");
    let what = if e.is_timeout() {
        tr!("timed out")
    } else if e.is_connect() {
        tr!("could not connect")
    } else {
        tr!("connection failed")
    };
    failed(tr!("Couldn't reach GitHub ({what}).", what = what))
}

fn http() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .user_agent(concat!("RoALT/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .redirect(Policy::custom(|a| {
            if a.previous().len() >= 5 {
                a.error("too many redirects")
            } else if allowed(a.url(), &ASSET_HOSTS) {
                crate::http::note(a.url().as_str(), Feature::Update);
                a.follow()
            } else {
                a.stop()
            }
        }))
        .connect_timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| {
            log::warn!("update: http client unavailable: {}", e.without_url());
            failed(tr!("RoALT's HTTP client couldn't start."))
        })
}

async fn get(http: &reqwest::Client, url: &str, accept: &'static str, max: u64, timeout: Duration) -> Result<Vec<u8>> {
    crate::http::note(url, Feature::Update);
    let mut resp = http.get(url).header(ACCEPT, accept).timeout(timeout).send().await.map_err(network)?;
    if !resp.status().is_success() {
        log::warn!("update: GitHub answered HTTP {}", resp.status().as_u16());
        return Err(failed(tr!("GitHub answered HTTP {status}.", status = resp.status().as_u16())));
    }
    let too_big = || {
        log::warn!("update: GitHub sent more than {max} bytes");
        failed(tr!("GitHub sent more than {kb} KB.", kb = max / 1_000))
    };
    if resp.content_length().is_some_and(|t| t > max) {
        return Err(too_big());
    }
    let mut out = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(network)? {
        if (out.len() + chunk.len()) as u64 > max {
            return Err(too_big());
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

async fn latest(app: &AppHandle, http: &reqwest::Client) -> Result<Option<Offer>> {
    let qa = crate::qa::refresh(app).await.inspect_err(|e| log::info!("QA update check failed: {e}")).ok().flatten();
    if DEV {
        return Ok(best(CURRENT, None, qa));
    }
    let stable = match get(http, LATEST, "application/vnd.github+json", MAX_JSON, Duration::from_secs(20)).await {
        Ok(body) => pick(&body, CURRENT),
        Err(e) => Err(e),
    };
    match stable {
        Ok(stable) => Ok(best(CURRENT, stable, qa)),
        Err(e) if qa.is_some() => {
            log::info!("update: offering only the QA build, stable unknown: {e}");
            Ok(best(CURRENT, None, qa))
        }
        Err(e) => Err(e),
    }
}

pub fn status(s: &App) -> AppUpdate {
    AppUpdate { current: CURRENT.into(), available: lock(&s.self_update.available).clone() }
}

pub async fn check(app: &AppHandle) -> Result<AppUpdate> {
    let available = latest(app, &http()?).await?.map(|o| o.version().to_owned());
    let s = app.state::<App>();
    *lock(&s.self_update.available) = available;
    Ok(status(&s))
}

pub fn switched(app: &AppHandle, on: bool) {
    if !on {
        *lock(&app.state::<App>().self_update.available) = None;
        let _ = app.emit(UPDATE_EVENT, status(&app.state::<App>()));
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        match check(&app).await {
            Ok(u) => {
                let _ = app.emit(UPDATE_EVENT, &u);
            }
            Err(e) => log::info!("RoALT update check failed: {e}"),
        }
    });
}

fn told_discord(app: &AppHandle, version: &str) {
    const KEY: &str = "discordToldUpdate";
    let db = &app.state::<App>().db;
    if db.setting_value(KEY).ok().flatten().as_deref() == Some(version) {
        return;
    }
    if crate::discord::notify(app, &[], crate::discord::Event::Update { version: version.to_owned() })
        && let Err(e) = db.set_setting_value(KEY, Some(version))
    {
        log::debug!("the told update isn't remembered: {e}");
    }
}

pub fn spawn(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        tauri::async_runtime::spawn_blocking(sweep);
        loop {
            let on = app
                .state::<App>()
                .db
                .settings()
                .inspect_err(|e| log::warn!("update check skipped, settings unreadable: {e}"))
                .is_ok_and(|v| v.self_update);
            if on {
                match check(&app).await {
                    Ok(u) if u.available.is_some() => {
                        let _ = app.emit(UPDATE_EVENT, &u);
                        told_discord(&app, u.available.as_deref().unwrap_or_default());
                    }
                    Ok(_) => {}
                    Err(e) => log::info!("RoALT update check failed: {e}"),
                }
            }
            tokio::time::sleep(CHECK_EVERY).await;
        }
    });
}

fn sweep() {
    let dirs = match std::fs::read_dir(std::env::temp_dir()) {
        Ok(d) => d,
        Err(e) => {
            log::debug!("update: temp dir unreadable: {e}");
            return;
        }
    };
    for d in dirs.flatten().filter(|d| d.file_name().to_string_lossy().starts_with(TEMP_PREFIX)) {
        if let Err(e) = std::fs::remove_dir_all(d.path()) {
            log::info!("could not delete {}: {e}", d.path().display());
        }
    }
}

pub async fn install(app: &AppHandle) -> Result<()> {
    let s = app.state::<App>();
    exclusive(app, &s, async {
        idle(&s)?;
        let http = http()?;
        let offer = latest(app, &http).await?.ok_or_else(|| AppError::Invalid(tr!("RoALT is up to date.")))?;
        let joining = matches!(offer, Offer::Qa(_)) && !crate::qa::BUILD;
        run_offer(&s, &http, offer, || if joining { crate::qa::joining(&s.db) } else { Ok(()) }).await
    })
    .await
}

pub async fn install_stable(app: &AppHandle, before_run: impl FnOnce(&str) -> Result<()>) -> Result<()> {
    let s = app.state::<App>();
    exclusive(app, &s, async {
        idle(&s)?;
        let http = http()?;
        let body = get(&http, LATEST, "application/vnd.github+json", MAX_JSON, Duration::from_secs(20)).await?;
        let release =
            pick(&body, "0.0.0")?.ok_or_else(|| AppError::Invalid(tr!("GitHub's answer couldn't be read.")))?;
        let version = release.version.clone();
        run_offer(&s, &http, Offer::Stable(release), || before_run(&version)).await
    })
    .await
}

async fn exclusive(app: &AppHandle, s: &App, work: impl std::future::Future<Output = Result<()>>) -> Result<()> {
    s.self_update
        .installing
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .map_err(|_| AppError::Invalid(tr!("RoALT is already being updated.")))?;
    let result = work.await;
    match &result {
        Ok(()) => app.exit(0),
        Err(e) => {
            log::warn!("RoALT update failed: {e}");
            s.self_update.installing.store(false, Ordering::SeqCst);
        }
    }
    result
}

fn idle(s: &App) -> Result<()> {
    if s.bulk.any_busy() {
        return Err(AppError::Invalid(tr!(
            "Wait for the running launch, batch or auto-rejoin to finish, then update RoALT."
        )));
    }
    if s.update.installing() {
        return Err(AppError::Invalid(tr!("Wait for Roblox's installer to finish, then update RoALT.")));
    }
    Ok(())
}

async fn run_offer(
    s: &App,
    http: &reqwest::Client,
    offer: Offer,
    before_run: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let (key, version, file) = (offer.key(), offer.version().to_owned(), offer.file());
    *lock(&s.self_update.available) = Some(version.clone());
    #[cfg(not(windows))]
    let target = replaceable(&version)?;
    let (bytes, sig) = match offer {
        Offer::Stable(release) => {
            let refused = || {
                AppError::Invalid(tr!("The downloaded RoALT installer was not run: its signature file is malformed."))
            };
            let sig = get(http, &release.sig, "application/octet-stream", MAX_SIG, Duration::from_secs(30)).await?;
            let sig = std::str::from_utf8(&sig).ok().and_then(base64).filter(|s| s.len() == 64).ok_or_else(refused)?;
            (get(http, &release.exe, "application/octet-stream", MAX_INSTALLER, Duration::from_secs(600)).await?, sig)
        }
        Offer::Qa(build) => crate::qa::download(s, &build, &file).await?,
    };

    let dir = TempDir::new(TEMP_PREFIX)?;
    let file_path = dir.0.join(&file);
    let checked = file_path.clone();
    let pinned = blocking(move || write_verified(&checked, &file, &bytes, &sig, &key)).await??;
    idle(s)?;
    before_run()?;
    log::info!("installing RoALT {version} (signature checked)");
    #[cfg(windows)]
    {
        Command::new(&file_path)
            .args(INSTALLER_ARGS)
            .current_dir(&dir.0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| AppError::Internal(tr!("Could not start RoALT's installer: {why}", why = e)))?;
        std::mem::forget((pinned, dir));
    }
    #[cfg(target_os = "macos")]
    {
        drop(pinned);
        let stage = dir.0.join("stage");
        std::fs::create_dir_all(&stage)?;
        let status = Command::new("/usr/bin/tar")
            .args(["-xzf"])
            .arg(&file_path)
            .arg("-C")
            .arg(&stage)
            .status()
            .map_err(|e| AppError::Internal(tr!("Could not start RoALT's installer: {why}", why = e)))?;
        let new_app = stage.join("RoALT.app");
        if !status.success() || !new_app.is_dir() {
            return Err(AppError::Internal(tr!(
                "Could not start RoALT's installer: {why}",
                why = "archive extraction failed"
            )));
        }
        let backup = target.with_extension("app.old");
        let _ = std::fs::remove_dir_all(&backup);
        std::fs::rename(&target, &backup)
            .map_err(|e| AppError::Internal(tr!("Could not start RoALT's installer: {why}", why = e)))?;
        if let Err(e) = std::fs::rename(&new_app, &target).or_else(|_| copy_dir_all(&new_app, &target)) {
            let _ = std::fs::rename(&backup, &target);
            return Err(AppError::Internal(tr!("Could not start RoALT's installer: {why}", why = e)));
        }
        let _ = std::fs::remove_dir_all(&backup);
        let _ = Command::new("/usr/bin/open")
            .arg("-n")
            .arg(&target)
            .arg("--args")
            .args(crate::watchdog::after_this())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt;
        drop(pinned);
        let parent = target.parent().ok_or_else(|| AppError::Internal("AppImage folder is unknown.".into()))?;
        let staged = parent.join(format!(".roalt-update-{}.AppImage", std::process::id()));
        std::fs::copy(&file_path, &staged)
            .and_then(|_| std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755)))
            .and_then(|()| std::fs::rename(&staged, &target))
            .map_err(|e| {
                let _ = std::fs::remove_file(&staged);
                AppError::Internal(tr!("Could not start RoALT's installer: {why}", why = e))
            })?;
        let _ = crate::platform::host_command(&target)
            .args(crate::watchdog::after_this())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
    Ok(())
}

#[cfg(not(windows))]
fn replaceable(version: &str) -> Result<std::path::PathBuf> {
    #[cfg(target_os = "macos")]
    let target = current_app_bundle();
    #[cfg(target_os = "linux")]
    let target = std::env::var_os("APPIMAGE").filter(|v| !v.is_empty()).map(std::path::PathBuf::from);
    #[cfg(target_os = "macos")]
    if target.as_deref().is_some_and(runs_from_download) {
        return Err(AppError::Invalid(tr!(
            "Move RoALT to your Applications folder, open it from there, then update again."
        )));
    }
    target.filter(|t| t.parent().is_some_and(can_write)).ok_or_else(|| {
        AppError::Invalid(tr!(
            "RoALT can't update this copy by itself. Get version {version} from GitHub Releases.",
            version = version
        ))
    })
}

#[cfg(not(windows))]
fn can_write(dir: &Path) -> bool {
    let probe = dir.join(format!(".roalt-write-{}", std::process::id()));
    let ok = File::create_new(&probe).is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

#[cfg(target_os = "macos")]
fn runs_from_download(app: &Path) -> bool {
    app.starts_with("/Volumes") || app.components().any(|c| c.as_os_str() == "AppTranslocation")
}

#[cfg(target_os = "macos")]
fn current_app_bundle() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let contents = exe.parent()?.parent()?;
    let app = contents.parent()?;
    app.extension().is_some_and(|e| e == "app").then(|| app.to_path_buf())
}

#[cfg(target_os = "macos")]
fn copy_dir_all(src: &Path, dst: &Path) -> std::io::Result<()> {
    let status = Command::new("/bin/cp").args(["-R"]).arg(src).arg(dst).status()?;
    if status.success() { Ok(()) } else { Err(std::io::Error::other("cp -R failed")) }
}
