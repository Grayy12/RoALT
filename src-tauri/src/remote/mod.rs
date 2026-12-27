pub mod account;
mod broadcasts;
mod connection;
pub mod crypto;
mod devices;
pub mod dispatch;
pub mod history;
pub mod offline;
mod outbound;
mod pairing;
pub mod plus;
pub mod preview;
mod preview_stream;
pub mod protocol;
mod reconnect;
pub mod schedule;
pub mod scope;
mod shot;
mod viewers;
pub mod webpush;

#[cfg(test)]
mod pairing_tests;
#[cfg(test)]
mod session_tests;

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use connection::PendingClock;
use outbound::Outbound;
use p256::SecretKey;
use pairing::close_pairing;
use reconnect::{ArmedRelay, supervisor};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::{Notify, mpsc};
use tokio_tungstenite::tungstenite::Message as WsMsg;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use uuid::Uuid;
use viewers::DeviceBudget;
use zeroize::Zeroizing;

use self::crypto::{PcIdentity, SessionCipher};
use self::offline::{Arming, Goodbye};
use self::protocol::{RemoteEvent, RemotePreviewTarget};
use self::scope::{Reach, Scope};
use crate::App;
use crate::error::{AppError, Result};
use crate::model::{BulkProgress, LEGACY_RELAY_URL, RemotePlan, RemoteRole, RemoteSettings, RemoteState};
use crate::storage::RemoteDeviceRow;

pub use devices::{device_revoke, device_scope, device_update, status};
pub use pairing::{pair_approve, pair_cancel, pair_start};

const IDENTITY_KEY: &str = "remote_identity_v1";
const PAUSED_KEY: &str = "remote_paused";
const PROTO: u32 = 2;
const BIN_VERSION: u8 = 0x01;
const BIN_HEADER_LEN: usize = 17;
const SEAL_OVERHEAD: usize = 25;
const MAX_WIRE_FRAME: usize = 240 * 1024;
const GOODBYE_MAX: Duration = Duration::from_millis(500);
const MAX_RELAY_MESSAGE: usize = 64 * 1024 + 1024;

struct ActivePairing {
    pair_id: String,
    manual_code: String,
    qr_secret: Zeroizing<[u8; 32]>,
    expires_at: i64,
    joiner: Option<Uuid>,
    stage: PairStage,
    renewals: u8,
}

enum PairStage {
    Open,
    Committed { commit: [u8; 32], pc_ephem: SecretKey },
    Pending(PendingPair),
    Approved(Box<ApprovedPair>),
    Aborted,
}

struct PendingPair {
    device_id: Uuid,
    label: String,
    device_pubkey: Vec<u8>,
    pair_key: Zeroizing<[u8; 32]>,
    sas: Option<String>,
    transcript: [u8; 32],
}

struct ApprovedPair {
    row: RemoteDeviceRow,
    pair_key: Zeroizing<[u8; 32]>,
    transcript: [u8; 32],
    sas: Option<String>,
}

struct ViewerSession {
    device_id: Uuid,
    device_label: String,
    device_pubkey: Vec<u8>,
    role: RemoteRole,
    scope: Scope,
    reach: Reach,
    my_ephem_sk: SecretKey,
    my_ephem_pub: [u8; 65],
    cipher: Option<SessionCipher>,
    confirmed: bool,
    last_rx: Instant,
    snapshot_due: bool,
    wanted_previews: Vec<RemotePreviewTarget>,
    previews: Vec<RemotePreviewTarget>,
    preview_flows: HashMap<String, preview::Flow>,
    releases_refused: bool,
}

impl ViewerSession {
    fn watch(&mut self, wanted: Vec<RemotePreviewTarget>, limits: &preview::Limits) {
        self.previews.clone_from(&wanted);
        self.wanted_previews = wanted;
        preview::clamp_targets(&mut self.previews, limits);
        self.preview_flows.retain(|id, _| self.previews.iter().any(|t| &t.instance_id == id));
    }

    fn reach_now(&mut self, app: &AppHandle, vid: Uuid) -> bool {
        let reach = self.scope.resolve(&app.state::<App>().db);
        if self.reach == reach {
            return false;
        }
        self.reach = reach;
        crate::instances::remote_input::release_owner(vid);
        let wanted = dispatch::visible_previews(app, &self.reach, std::mem::take(&mut self.wanted_previews));
        self.watch(wanted, preview_limits(app.state::<App>().remote.plan()));
        true
    }
}

fn preview_limits(plan: Option<RemotePlan>) -> &'static preview::Limits {
    if plus::unlocked(plan) { &preview::FULL } else { &preview::FREE }
}

enum ControlSignal {
    Reload,
    Reconnect,
    OpenPair { pair_id: String, manual_code: String },
    ClosePair { pair_id: String },
    ExtendPair { pair_id: String },
    SendPairMsg { pair_id: String, viewer_id: Uuid, data: String },
    SyncTokens,
    PlusToken,
    Bye { why: Goodbye, until_sent: DropSignal },
    Pause,
    Broadcast,
}

type DropSignal = std::sync::mpsc::Sender<()>;

#[derive(Default)]
struct Broadcasts {
    accounts: bool,
    instances: bool,
    lock_state: bool,
    bulk: Vec<BulkProgress>,
}

struct Inner {
    state: RemoteState,
    error: Option<String>,
    pc_id: Option<Uuid>,
    pairing: Option<ActivePairing>,
    connected_viewers: HashMap<Uuid, Uuid>,
    watching: u32,
    paused: bool,
    plan: Option<RemotePlan>,
    offline_alerts: Option<bool>,
    exiting: bool,
    broadcasts: Broadcasts,
    ctrl_tx: Option<mpsc::UnboundedSender<ControlSignal>>,
}

pub struct Remote {
    inner: Mutex<Inner>,
    wake: Notify,
    plus: plus::Plus,
}

impl Remote {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Inner {
                state: RemoteState::Off,
                error: None,
                pc_id: None,
                pairing: None,
                connected_viewers: HashMap::new(),
                watching: 0,
                paused: false,
                plan: None,
                offline_alerts: None,
                exiting: false,
                broadcasts: Broadcasts::default(),
                ctrl_tx: None,
            }),
            wake: Notify::new(),
            plus: plus::Plus::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn send_ctrl(&self, sig: ControlSignal) {
        if let Some(tx) = &self.lock().ctrl_tx {
            let _ = tx.send(sig);
        }
        self.wake.notify_one();
    }

    fn pause(&self, paused: bool) {
        let open = {
            let mut g = self.lock();
            g.paused = paused;
            g.pairing.take_if(|_| paused)
        };
        if let Some(p) = open {
            close_pairing(self, p, "closed");
        }
        self.send_ctrl(if paused { ControlSignal::Pause } else { ControlSignal::Reconnect });
    }

    pub fn plan(&self) -> Option<RemotePlan> {
        self.lock().plan
    }

    fn exiting(&self) -> bool {
        self.lock().exiting
    }

    pub fn goodbye_at_exit(&self, why: Goodbye) {
        self.lock().exiting = true;
        self.goodbye(why);
    }

    pub fn goodbye(&self, why: Goodbye) {
        let (until_sent, dropped) = std::sync::mpsc::channel();
        self.send_ctrl(ControlSignal::Bye { why, until_sent });
        if dropped.recv_timeout(GOODBYE_MAX) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
            log::info!("remote: no time to tell the relay why this PC leaves ({why:?})");
        }
    }

    pub fn notify_settings_changed(&self) {
        self.send_ctrl(ControlSignal::Reload);
    }

    pub fn notify_network_changed(&self) {
        self.send_ctrl(ControlSignal::Reload);
    }
}

pub fn effective_pc_name(remote: &RemoteSettings) -> String {
    let trimmed = remote.pc_name.trim();
    if !trimmed.is_empty() {
        return trimmed.chars().take(48).collect();
    }
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .map(|s| s.trim().chars().take(48).collect::<String>())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "My PC".into())
}

fn is_official_relay(relay_url: &str) -> bool {
    relay_url == RemoteSettings::default().relay_url
}

pub fn validate_relay_url(raw: &str) -> Result<String> {
    let s = raw.trim();
    if s.is_empty() || s == LEGACY_RELAY_URL {
        return Ok(RemoteSettings::default().relay_url);
    }
    let u = url::Url::parse(s).map_err(|_| AppError::Invalid(tr!("Invalid relay URL.")))?;
    let host = u.host_str().unwrap_or("");
    if host == "remote.roalt.dev" {
        return Ok(RemoteSettings::default().relay_url);
    }
    let ok = match u.scheme() {
        "wss" => !host.is_empty(),
        "ws" => host == "localhost" || host == "127.0.0.1" || host == "[::1]",
        _ => false,
    };
    if !ok {
        return Err(AppError::Invalid(tr!("Relay URL must use wss:// (or ws://localhost for local testing).")));
    }
    if u.scheme() == "wss" && (u.path() != "/ws/remote" || u.query().is_some() || u.fragment().is_some()) {
        return Err(AppError::Invalid(tr!("A custom relay's URL must end in /ws/remote.")));
    }
    Ok(u.into())
}

fn load_or_create_identity(s: &App) -> Result<PcIdentity> {
    static CREATING: Mutex<()> = Mutex::new(());
    let _one = CREATING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(raw) = s.db.setting_value(IDENTITY_KEY)? {
        let mut id = serde_json::from_str::<PcIdentity>(&raw).map_err(|_| AppError::Crypto)?;
        let want = crypto::pc_id_for_secret_hash(&id.pc_secret_hash_hex());
        if id.pc_id != want {
            id.pc_id = want;
            let json = serde_json::to_string(&id).map_err(|_| AppError::Crypto)?;
            s.db.set_setting_value(IDENTITY_KEY, Some(&json))?;
        }
        return Ok(id);
    }
    let id = PcIdentity::generate();
    let json = serde_json::to_string(&id).map_err(|_| AppError::Crypto)?;
    s.db.set_setting_value(IDENTITY_KEY, Some(&json))?;
    Ok(id)
}

fn relay_identity(s: &App, relay_url: &str) -> Result<PcIdentity> {
    load_or_create_identity(s)?.for_relay(relay_url, is_official_relay(relay_url))
}

fn emit_changed(app: &AppHandle) {
    let _ = app.emit("remote://changed", ());
}

pub fn set_paused(app: &AppHandle, paused: bool) -> Result<()> {
    let s = app.state::<App>();
    s.db.set_setting_value(PAUSED_KEY, paused.then_some("1"))?;
    s.remote.pause(paused);
    emit_changed(app);
    crate::tray::refresh(app);
    Ok(())
}

fn is_paused(app: &AppHandle) -> bool {
    app.state::<App>().remote.lock().paused
}

pub fn watching(app: &AppHandle) -> bool {
    app.state::<App>().remote.lock().watching > 0
}

pub fn spawn(app: AppHandle) {
    let (ctrl_tx, ctrl_rx) = mpsc::unbounded_channel();
    let paused = app.state::<App>().db.setting_value(PAUSED_KEY).ok().flatten().is_some();
    {
        let s = app.state::<App>();
        let mut g = s.remote.lock();
        g.ctrl_tx = Some(ctrl_tx);
        g.paused = paused;
    }
    plus::spawn(app.clone());
    schedule::spawn(app.clone());
    tauri::async_runtime::spawn(supervisor(app, ctrl_rx));
}

fn set_state(app: &AppHandle, state: RemoteState, error: Option<String>) {
    let s = app.state::<App>();
    let changed = {
        let mut g = s.remote.lock();
        let diff = g.state != state || g.error != error;
        g.state = state;
        g.error = error;
        diff
    };
    if changed {
        emit_changed(app);
    }
}

fn wrap_binary(viewer_id: Uuid, payload: &[u8]) -> WsMsg {
    let mut out = Vec::with_capacity(BIN_HEADER_LEN + payload.len());
    out.push(BIN_VERSION);
    out.extend_from_slice(viewer_id.as_bytes());
    out.extend_from_slice(payload);
    WsMsg::Binary(out.into())
}

fn fits_frame(plaintext_len: usize) -> bool {
    BIN_HEADER_LEN + SEAL_OVERHEAD + plaintext_len <= MAX_WIRE_FRAME
}

fn pc_name(app: &AppHandle) -> String {
    effective_pc_name(&app.state::<App>().db.settings().unwrap_or_default().remote)
}

fn previews_allowed(app: &AppHandle, role: RemoteRole) -> bool {
    role == RemoteRole::Control || app.state::<App>().db.settings().is_ok_and(|s| s.remote.allow_view_previews)
}

fn rpc_error(req_id: u32, code: &str, error: String) -> RemoteEvent {
    RemoteEvent::RpcResult { req_id, ok: false, data: None, error: Some(error), code: Some(code.to_owned()) }
}

enum Outgoing {
    Event(Box<RemoteEvent>),
    ScreenshotPart(Vec<u8>),
}

struct Link<'a> {
    app: &'a AppHandle,
    identity: &'a PcIdentity,
    out: Outbound,
    sessions: HashMap<Uuid, ViewerSession>,
    budgets: HashMap<Uuid, DeviceBudget>,
    rpc_out_tx: mpsc::UnboundedSender<(Uuid, Outgoing)>,
    broadcast_at: Option<Instant>,
    last_broadcast: Instant,
    pending: PendingClock,
    paid_relay: bool,
    relay_url: &'a str,
    arming: Arming,
    left_armed: &'a mut Option<ArmedRelay>,
}

fn relay_socket_config() -> WebSocketConfig {
    WebSocketConfig::default().max_message_size(Some(MAX_RELAY_MESSAGE)).max_frame_size(Some(MAX_RELAY_MESSAGE))
}

fn pc_hello(identity: &PcIdentity, allowed_tokens: &[String]) -> serde_json::Value {
    serde_json::json!({
        "t": "pc_hello",
        "proto": PROTO,
        "app": env!("CARGO_PKG_VERSION"),
        "pcId": identity.pc_id,
        "pcSecretHash": identity.pc_secret_hash_hex(),
        "allowedTokens": allowed_tokens,
    })
}
