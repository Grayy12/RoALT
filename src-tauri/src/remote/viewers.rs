use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use tauri::{AppHandle, Emitter, Manager};
use tokio_tungstenite::tungstenite::Message as WsMsg;
use uuid::Uuid;

use super::outbound::send_event_to;
use super::{
    ControlSignal, Link, Outgoing, ViewerSession, dispatch, emit_changed, is_paused, pc_name, plus, preview,
    preview_limits, previews_allowed, rpc_error, shot, webpush, wrap_binary,
};
use crate::App;
use crate::commands::now_ms;
use crate::instances::remote_input;
use crate::model::{RemotePlan, RemoteRole};
use crate::remote::crypto::{
    DIR_PC_TO_VIEWER, DIR_VIEWER_TO_PC, FRAME_DATA, FRAME_HANDSHAKE, SessionCipher, build_handshake, new_ephemeral_key,
    pubkey_bytes, sha256_hex, verify_handshake,
};
use crate::remote::protocol::{APP_KIND_JSON, RemoteCommand, RemoteEvent, RemoteRpcRequest};
use crate::remote::scope::Reach;

const SESSIONS_PER_DEVICE: usize = 3;
pub(super) const RPC_BURST: f32 = 30.0;
pub(super) const RPC_PER_SEC: f32 = 10.0;
const SNAPSHOT_BURST: f32 = 2.0;
const SNAPSHOT_PER_SEC: f32 = 0.5;
const INPUT_BURST: f32 = 120.0;
const INPUT_PER_SEC: f32 = 240.0;
pub(super) const RELEASE_BURST: f32 = 60.0;
const RELEASE_PER_SEC: f32 = 120.0;
const SHOT_BURST: f32 = 1.0;
const SHOTS_PER_SEC: f32 = 0.2;
const RPCS_IN_FLIGHT: usize = 4;

pub(super) fn needs_plus(cmd: &RemoteCommand, plan: Option<RemotePlan>) -> bool {
    use RemoteCommand as C;
    let paid = match cmd {
        C::InputTouch { .. } | C::InputKey { .. } | C::InputCamera { .. } => !dispatch::is_release(cmd),
        C::History { .. }
        | C::Playtime { .. }
        | C::CrashDetail { .. }
        | C::AccountSettings { .. }
        | C::AccountSettingsSet { .. }
        | C::RejoinCrashed
        | C::Screenshot { .. }
        | C::ScheduleAdd { .. } => true,
        _ => false,
    };
    paid && !plus::unlocked(plan)
}

pub(super) struct Bucket {
    tokens: f32,
    burst: f32,
    per_sec: f32,
    at: Instant,
}

impl Bucket {
    pub(super) fn new(now: Instant, burst: f32, per_sec: f32) -> Self {
        Self { tokens: burst, burst, per_sec, at: now }
    }

    pub(super) fn take(&mut self, now: Instant) -> bool {
        self.tokens =
            (self.tokens + now.saturating_duration_since(self.at).as_secs_f32() * self.per_sec).min(self.burst);
        self.at = now;
        let ok = self.tokens >= 1.0;
        if ok {
            self.tokens -= 1.0;
        }
        ok
    }
}

pub(super) struct DeviceBudget {
    rpcs: Bucket,
    snapshots: Bucket,
    pub(super) inputs: Bucket,
    pub(super) releases: Bucket,
    shots: Bucket,
    in_flight: Arc<AtomicUsize>,
}

impl DeviceBudget {
    pub(super) fn new(now: Instant) -> Self {
        Self {
            rpcs: Bucket::new(now, RPC_BURST, RPC_PER_SEC),
            snapshots: Bucket::new(now, SNAPSHOT_BURST, SNAPSHOT_PER_SEC),
            inputs: Bucket::new(now, INPUT_BURST, INPUT_PER_SEC),
            releases: Bucket::new(now, RELEASE_BURST, RELEASE_PER_SEC),
            shots: Bucket::new(now, SHOT_BURST, SHOTS_PER_SEC),
            in_flight: Arc::default(),
        }
    }
}

pub(super) fn refuse_lift(releases: &mut Bucket, refused_before: &mut bool, now: Instant) -> Option<bool> {
    if releases.take(now) {
        *refused_before = false;
        return None;
    }
    Some(!std::mem::replace(refused_before, true))
}

struct InFlight(Arc<AtomicUsize>);

impl InFlight {
    fn start(count: &Arc<AtomicUsize>) -> Self {
        count.fetch_add(1, Ordering::SeqCst);
        Self(count.clone())
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

pub(super) fn kick(viewer_id: Uuid, reason: Option<&str>) -> WsMsg {
    WsMsg::Text(serde_json::json!({"t": "kick_viewer", "viewerId": viewer_id, "code": reason}).to_string().into())
}

pub(super) fn join_refusal(paused: bool, crowded: bool) -> Option<&'static str> {
    if paused {
        Some("paused")
    } else if crowded {
        Some("device_sessions")
    } else {
        None
    }
}

fn current_access(app: &AppHandle, device_id: Uuid) -> Option<(RemoteRole, Reach)> {
    if is_paused(app) {
        return None;
    }
    let db = &app.state::<App>().db;
    db.remote_device(&device_id.to_string()).ok().flatten().map(|d| (d.role, d.scope.resolve(db)))
}

fn forbidden(req_id: u32) -> RemoteEvent {
    rpc_error(req_id, "forbidden", "This device is no longer allowed on this PC.".into())
}

fn previews_off(req_id: u32) -> RemoteEvent {
    rpc_error(req_id, "previews_off", "Live previews are off for view-only devices on this PC.".into())
}

fn device_sessions(sessions: &HashMap<Uuid, ViewerSession>, did: Uuid, vid: Uuid) -> usize {
    sessions.iter().filter(|(v, s)| s.device_id == did && **v != vid).count()
}

impl Link<'_> {
    pub(super) fn forget(&mut self, vid: Uuid) {
        if self.sessions.remove(&vid).is_some() {
            remote_input::release_owner(vid);
        }
        if self.app.state::<App>().remote.lock().connected_viewers.remove(&vid).is_some() {
            emit_changed(self.app);
        }
    }

    pub(super) async fn drop_viewer(&mut self, vid: Uuid) {
        self.forget(vid);
        self.out.send(kick(vid, None)).await;
    }

    pub(super) async fn viewer_joined(&mut self, vid: Uuid, did: Uuid, token_hash: &str) {
        let app = self.app;
        let dev = app
            .state::<App>()
            .db
            .remote_device(&did.to_string())
            .ok()
            .flatten()
            .filter(|d| sha256_hex(&d.room_token) == token_hash);
        let refusal = join_refusal(is_paused(app), device_sessions(&self.sessions, did, vid) >= SESSIONS_PER_DEVICE);
        let (Some(dev), None) = (dev, refusal) else {
            self.out.send(kick(vid, refusal)).await;
            return;
        };
        let Ok(signing) = self.identity.signing_key() else { return };
        let ephem_sk = new_ephemeral_key();
        let ephem_pub = pubkey_bytes(&ephem_sk);
        let hs = build_handshake(&signing, &ephem_sk, DIR_PC_TO_VIEWER, self.identity.pc_id, did);
        self.out.send(wrap_binary(vid, &hs)).await;
        self.forget(vid);
        self.sessions.insert(
            vid,
            ViewerSession {
                device_id: did,
                device_label: dev.label,
                device_pubkey: dev.pubkey,
                role: dev.role,
                reach: dev.scope.resolve(&app.state::<App>().db),
                scope: dev.scope,
                my_ephem_sk: ephem_sk,
                my_ephem_pub: ephem_pub,
                cipher: None,
                confirmed: false,
                last_rx: Instant::now(),
                snapshot_due: false,
                wanted_previews: Vec::new(),
                previews: Vec::new(),
                preview_flows: HashMap::new(),
                releases_refused: false,
            },
        );
    }

    pub(super) async fn on_frame(&mut self, vid: Uuid, payload: &[u8]) {
        let app = self.app;
        let Some(sess) = self.sessions.get_mut(&vid) else { return };

        if payload[0] == FRAME_HANDSHAKE && sess.cipher.is_none() {
            let Ok(viewer_ephem_pub) =
                verify_handshake(&sess.device_pubkey, payload, DIR_VIEWER_TO_PC, self.identity.pc_id, sess.device_id)
            else {
                log::warn!("remote: invalid handshake from viewer {vid}; kicking");
                self.drop_viewer(vid).await;
                return;
            };
            if let Ok(cipher) =
                SessionCipher::derive(&sess.my_ephem_sk, &viewer_ephem_pub, &sess.my_ephem_pub, &viewer_ephem_pub, true)
            {
                sess.cipher = Some(cipher);
            }
            return;
        }
        if payload[0] != FRAME_DATA {
            return;
        }
        let Some(cipher) = sess.cipher.as_mut() else { return };
        let Ok(pt) = cipher.open(payload) else {
            log::warn!("remote: decrypt/replay error from viewer {vid}; kicking");
            self.drop_viewer(vid).await;
            return;
        };
        let now = Instant::now();
        sess.last_rx = now;
        if !sess.confirmed {
            sess.confirmed = true;
            sess.snapshot_due = true;
            let first = app.state::<App>().db.remote_device_touch_seen(&sess.device_id.to_string(), now_ms());
            app.state::<App>().remote.lock().connected_viewers.insert(vid, sess.device_id);
            if let Ok(Some(first)) = first {
                log::info!("remote: device {:?} connected for the first time", sess.device_label);
                let _ = app
                    .emit("remote://pairing", serde_json::json!({ "outcome": "paired", "label": sess.device_label }));
                if !first.replaced.is_empty() {
                    app.state::<App>().remote.send_ctrl(ControlSignal::SyncTokens);
                }
            }
            emit_changed(app);
        }
        if pt.first() != Some(&APP_KIND_JSON) {
            return;
        }
        let budget = self.budgets.entry(sess.device_id).or_insert_with(|| DeviceBudget::new(now));
        let req = match serde_json::from_slice::<RemoteRpcRequest>(&pt[1..]) {
            Ok(r) => r,
            Err(_) if !budget.rpcs.take(now) => return,
            Err(e) => {
                let val = serde_json::from_slice::<serde_json::Value>(&pt[1..]).ok();
                let op = val
                    .as_ref()
                    .and_then(|v| v.get("op")?.as_str())
                    .filter(|op| op.len() <= 32 && op.chars().all(|c| c.is_ascii_alphanumeric()))
                    .unwrap_or("?");
                log::warn!(
                    "remote: unreadable request from {}: {:?} error, op {op}, {} bytes",
                    sess.device_label,
                    e.classify(),
                    pt.len() - 1
                );
                let req_id = val.as_ref().and_then(|v| v.get("reqId")?.as_u64()).and_then(|n| u32::try_from(n).ok());
                if let Some(req_id) = req_id {
                    let ev = rpc_error(
                        req_id,
                        "bad_request",
                        "RoALT did not understand this request. Reload the dashboard or update RoALT.".into(),
                    );
                    send_event_to(&self.out, vid, cipher, &ev).await;
                }
                return;
            }
        };
        let release = dispatch::is_release(&req.cmd);
        let refused = match &req.cmd {
            RemoteCommand::PreviewAck { .. } | RemoteCommand::RequestSnapshot => false,
            _ if release => match refuse_lift(&mut budget.releases, &mut sess.releases_refused, now) {
                None => false,
                Some(false) => return,
                Some(true) => {
                    if sess.role == RemoteRole::Control {
                        remote_input::release_owner(vid);
                    }
                    true
                }
            },
            RemoteCommand::InputTouch { .. } | RemoteCommand::InputKey { .. } | RemoteCommand::InputCamera { .. } => {
                !budget.inputs.take(now)
            }
            RemoteCommand::SubscribePreviews { .. } => !budget.rpcs.take(now),
            _ => budget.in_flight.load(Ordering::SeqCst) >= RPCS_IN_FLIGHT || !budget.rpcs.take(now),
        };
        if refused {
            let ev = rpc_error(req.req_id, "rate_limited", "Too many requests. Wait a moment and try again.".into());
            send_event_to(&self.out, vid, cipher, &ev).await;
            return;
        }
        let plan = app.state::<App>().remote.plan();
        if needs_plus(&req.cmd, plan) {
            let ev =
                rpc_error(req.req_id, "plus_required", "This needs Remote Plus. Buy it in RoALT on that PC.".into());
            send_event_to(&self.out, vid, cipher, &ev).await;
            return;
        }
        match req.cmd {
            RemoteCommand::RequestSnapshot => sess.snapshot_due = true,
            RemoteCommand::PreviewAck { instance_id, seq } => {
                if instance_id.len() <= preview::MAX_INSTANCE_ID
                    && let Some(flow) = sess.preview_flows.get_mut(&instance_id)
                {
                    flow.acked(seq, now);
                }
            }
            RemoteCommand::SubscribePreviews { mut targets } => {
                let refused = !targets.is_empty() && !previews_allowed(app, sess.role);
                if refused {
                    targets.clear();
                }
                sess.watch(dispatch::visible_previews(app, &sess.reach, targets), preview_limits(plan));
                let ev = if refused {
                    previews_off(req.req_id)
                } else {
                    RemoteEvent::RpcResult {
                        req_id: req.req_id,
                        ok: true,
                        data: Some(serde_json::json!({"subscribed": sess.previews.len()})),
                        error: None,
                        code: None,
                    }
                };
                if let Some(cipher) = sess.cipher.as_mut() {
                    send_event_to(&self.out, vid, cipher, &ev).await;
                }
            }
            RemoteCommand::PushSubscribe { endpoint, p256dh, auth, vapid } => {
                let sub = webpush::PushSub { endpoint, p256dh, auth, vapid };
                let ev = webpush::subscribe(app, req.req_id, &sess.device_id.to_string(), Some(sub));
                send_event_to(&self.out, vid, cipher, &ev).await;
                self.arm_offline_alerts().await;
            }
            RemoteCommand::PushUnsubscribe => {
                let ev = webpush::subscribe(app, req.req_id, &sess.device_id.to_string(), None);
                send_event_to(&self.out, vid, cipher, &ev).await;
                self.arm_offline_alerts().await;
            }
            cmd @ (RemoteCommand::InputTouch { .. }
            | RemoteCommand::InputKey { .. }
            | RemoteCommand::InputCamera { .. }) => {
                let ev = dispatch::input(app, vid, sess.device_id, sess.role, &sess.reach, req.req_id, cmd);
                send_event_to(&self.out, vid, cipher, &ev).await;
            }
            RemoteCommand::Screenshot { id } => {
                let refusal = if !previews_allowed(app, sess.role) {
                    Some(previews_off(req.req_id))
                } else if !budget.shots.take(now) {
                    Some(rpc_error(req.req_id, "limit", "You can take one screenshot every 5 seconds.".into()))
                } else {
                    None
                };
                if let Some(ev) = refusal {
                    send_event_to(&self.out, vid, cipher, &ev).await;
                    return;
                }
                let (app, label, device_id, out_tx) =
                    (app.clone(), sess.device_label.clone(), sess.device_id, self.rpc_out_tx.clone());
                let slot = InFlight::start(&budget.in_flight);
                tauri::async_runtime::spawn(async move {
                    let _slot = slot;
                    let (answer, parts) = match current_access(&app, device_id) {
                        Some((_, reach)) => dispatch::screenshot(&app, &label, &reach, req.req_id, id).await,
                        None => (forbidden(req.req_id), Vec::new()),
                    };
                    let _ = out_tx.send((vid, Outgoing::Event(Box::new(answer))));
                    for part in parts {
                        let _ = out_tx.send((vid, Outgoing::ScreenshotPart(part)));
                        tokio::time::sleep(shot::PART_GAP).await;
                    }
                });
            }
            other => {
                let app_c = app.clone();
                let label = sess.device_label.clone();
                let device_id = sess.device_id;
                let out_tx = self.rpc_out_tx.clone();
                let req_id = req.req_id;
                let slot = InFlight::start(&budget.in_flight);
                tauri::async_runtime::spawn(async move {
                    let _slot = slot;
                    let ev = match current_access(&app_c, device_id) {
                        Some((role, reach)) => {
                            let device = device_id.to_string();
                            dispatch::execute(
                                &app_c,
                                dispatch::Caller { label: &label, device: Some(&device) },
                                role,
                                &reach,
                                req_id,
                                other,
                            )
                            .await
                        }
                        None => forbidden(req_id),
                    };
                    let _ = out_tx.send((vid, Outgoing::Event(Box::new(ev))));
                });
            }
        }
    }

    pub(super) async fn flush_snapshots(&mut self) {
        let now = Instant::now();
        let mut name = None;
        for (vid, sess) in &mut self.sessions {
            if !sess.snapshot_due {
                continue;
            }
            sess.reach_now(self.app, *vid);
            let Some(cipher) = sess.cipher.as_mut() else { continue };
            if !self.budgets.entry(sess.device_id).or_insert_with(|| DeviceBudget::new(now)).snapshots.take(now) {
                continue;
            }
            sess.snapshot_due = false;
            let name = name.get_or_insert_with(|| pc_name(self.app));
            for ev in dispatch::build_snapshot(self.app, name, sess.role, &sess.reach) {
                send_event_to(&self.out, *vid, cipher, &ev).await;
            }
        }
    }
}
