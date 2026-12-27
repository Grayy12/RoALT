use std::collections::HashMap;
use std::time::{Duration, Instant};

use futures_util::{Stream, StreamExt};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message as WsMsg;
use uuid::Uuid;

use super::outbound::{Outbound, send_event_to};
use super::pairing::{handle_pair_join, handle_pair_left, pairing_open, renew_taken_pairing, send_pair_mode};
use super::preview_stream::{
    EncodedPreview, due_previews, encode_previews, next_preview_at, publish_watching, send_previews,
};
use super::reconnect::ArmedRelay;
use super::viewers::kick;
use super::{
    BIN_HEADER_LEN, BIN_VERSION, ControlSignal, Link, Outgoing, PairStage, dispatch, emit_changed, is_paused, offline,
    pc_hello, pc_name, plus, preview, preview_limits, previews_allowed, relay_socket_config, set_state,
    validate_relay_url, wrap_binary,
};
use crate::App;
use crate::commands::now_ms;
use crate::instances::remote_input;
use crate::model::{RemotePlan, RemoteRole, RemoteState};
use crate::remote::crypto::{PcIdentity, sha256_hex};
use crate::remote::offline::{Arming, Goodbye, Wanted};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const CLOSE_ANSWER_MAX: Duration = Duration::from_secs(2);
const RELAY_SILENCE: Duration = Duration::from_secs(60);
const VIEWER_SILENCE: Duration = Duration::from_secs(15);
pub(super) const METRICS_EVERY: Duration = Duration::from_secs(3);
const PENDING_TICK_MAX: Duration = Duration::from_secs(6);
const BROADCAST_EVERY: Duration = Duration::from_millis(500);

pub(super) enum ConnEnd {
    Upgrade,
    Failed(String),
}

impl From<String> for ConnEnd {
    fn from(why: String) -> Self {
        Self::Failed(why)
    }
}

impl From<&str> for ConnEnd {
    fn from(why: &str) -> Self {
        Self::Failed(why.to_owned())
    }
}

fn current_token_hashes(app: &AppHandle) -> Vec<String> {
    if is_paused(app) {
        return Vec::new();
    }
    app.state::<App>().db.remote_devices().unwrap_or_default().into_iter().map(|d| sha256_hex(&d.room_token)).collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum After {
    Stay,
    Close,
    Leave,
}

pub(super) struct PendingClock {
    last: Instant,
}

impl PendingClock {
    pub(super) fn new(now: Instant) -> Self {
        Self { last: now }
    }

    pub(super) fn spend(&mut self, db: &crate::storage::Db, now: Instant, counting: bool) -> Vec<String> {
        let spent = now.saturating_duration_since(std::mem::replace(&mut self.last, now)).min(PENDING_TICK_MAX);
        if !counting {
            return Vec::new();
        }
        db.remote_devices_spend_pending(i64::try_from(spent.as_millis()).unwrap_or(i64::MAX)).unwrap_or_default()
    }
}

impl Link<'_> {
    async fn leave(&mut self) -> After {
        if self.arming.armed() {
            self.out.goodbye(Goodbye::Off, None).await;
        }
        self.out.close().await;
        After::Leave
    }

    pub(super) async fn arm_offline_alerts(&mut self) {
        if self.app.state::<App>().remote.exiting() {
            return;
        }
        let wanted = Wanted::now(self.app, self.identity.pc_id);
        for message in self.arming.update(wanted.as_ref(), Instant::now()) {
            self.out.text(message).await;
        }
        *self.left_armed = self.arming.armed().then(|| ArmedRelay::new(self.relay_url, self.identity));
    }

    async fn set_plan(&mut self, plan: Option<RemotePlan>) {
        let app = self.app;
        let before = std::mem::replace(&mut app.state::<App>().remote.lock().plan, plan);
        if before == plan {
            return;
        }
        emit_changed(app);
        if !plus::unlocked(plan) {
            remote_input::release_all();
        }
        for sess in self.sessions.values_mut() {
            let wanted = std::mem::take(&mut sess.wanted_previews);
            sess.watch(wanted, preview_limits(plan));
        }
        self.broadcast(|reach| dispatch::metrics_events(app, reach)).await;
    }

    async fn on_relay_text(&mut self, val: &serde_json::Value) -> std::result::Result<(), ConnEnd> {
        let app = self.app;
        let str_of = |key: &str| val.get(key).and_then(|v| v.as_str());
        let uuid_of = |key: &str| str_of(key).and_then(|s| Uuid::parse_str(s).ok());
        match str_of("t").unwrap_or("") {
            "pc_ready" => {
                let plan = plus::plan_of(val).filter(|_| self.paid_relay);
                self.set_plan(plan).await;
                let alerts = val.get("alerts").and_then(serde_json::Value::as_u64) == Some(1);
                app.state::<App>().remote.lock().offline_alerts = Some(alerts);
                set_state(app, RemoteState::Connected, None);
                plus::connected(app, plan);
                offline::back_online(app, self.identity.pc_id, val);
                self.arming = Arming::on(alerts);
                self.arm_offline_alerts().await;
            }
            "tier" => {
                self.set_plan(plus::plan_of(val).filter(|_| self.paid_relay)).await;
                self.arm_offline_alerts().await;
            }
            "viewer_joined" => {
                if let (Some(vid), Some(did)) = (uuid_of("viewerId"), uuid_of("deviceId")) {
                    self.viewer_joined(vid, did, str_of("tokenHash").unwrap_or("")).await;
                }
            }
            "viewer_left" => {
                if let Some(vid) = uuid_of("viewerId") {
                    self.forget(vid);
                }
            }
            "pair_joined" => {
                if let (Some(pair_id), Some(vid), Some(data)) = (str_of("pairId"), uuid_of("viewerId"), str_of("data"))
                {
                    handle_pair_join(app, pair_id, vid, data);
                }
            }
            "pair_left" => {
                if let (Some(pair_id), Some(vid)) = (str_of("pairId"), uuid_of("viewerId")) {
                    handle_pair_left(app, pair_id, vid);
                }
            }
            "err" => match str_of("code").unwrap_or("unknown") {
                "forbidden" => return Err("Relay rejected PC credentials".into()),
                "upgrade_required" => return Err(ConnEnd::Upgrade),
                "pair_taken" => {
                    if let Some((pair_id, manual_code)) = str_of("pairId").and_then(|pid| renew_taken_pairing(app, pid))
                    {
                        self.out
                            .text(serde_json::json!({ "t": "pair_open", "pairId": pair_id, "manualCode": manual_code }))
                            .await;
                    }
                }
                "alerts_refused" => {
                    log::info!("remote: the relay refused to hold offline alerts; asking again in a minute");
                    self.arming.refused(Instant::now());
                }
                other => log::warn!("remote: relay error {:?}", other.chars().take(32).collect::<String>()),
            },
            _ => {}
        }
        Ok(())
    }

    async fn on_signal(&mut self, sig: ControlSignal) -> After {
        let app = self.app;
        let pairing_open = || app.state::<App>().remote.lock().pairing.as_ref().is_some_and(pairing_open);
        let no_devices = || app.state::<App>().db.remote_devices().map(|d| d.is_empty()).unwrap_or(true);
        let nothing_paired = || is_paused(app) || no_devices();
        match sig {
            ControlSignal::Reload => {
                let s = app.state::<App>();
                let st = s.db.settings().unwrap_or_default().remote;
                let relay_moved = validate_relay_url(&st.relay_url).ok().as_deref() != Some(self.relay_url);
                if !st.enabled
                    || (st.block_on_public_network && s.network.is_public())
                    || (nothing_paired() && !pairing_open())
                    || relay_moved
                {
                    return self.leave().await;
                }
                self.arm_offline_alerts().await;
                if !st.allow_view_previews {
                    for sess in self.sessions.values_mut().filter(|s| s.role == RemoteRole::Readonly) {
                        sess.watch(Vec::new(), &preview::FULL);
                    }
                }
            }
            ControlSignal::Reconnect => {
                self.out.close().await;
                return After::Close;
            }
            ControlSignal::OpenPair { pair_id, manual_code } => {
                self.out
                    .text(serde_json::json!({ "t": "pair_open", "pairId": pair_id, "manualCode": manual_code }))
                    .await;
            }
            ControlSignal::ClosePair { pair_id } => {
                self.out.text(serde_json::json!({ "t": "pair_close", "pairId": pair_id })).await;
                if !pairing_open() && no_devices() {
                    self.out.close().await;
                    return After::Close;
                }
            }
            ControlSignal::ExtendPair { pair_id } => {
                self.out.text(serde_json::json!({ "t": "pair_extend", "pairId": pair_id })).await;
            }
            ControlSignal::SendPairMsg { pair_id, viewer_id, data } => {
                self.out
                    .text(
                        serde_json::json!({ "t": "pair_msg", "pairId": pair_id, "viewerId": viewer_id, "data": data }),
                    )
                    .await;
            }
            ControlSignal::SyncTokens => {
                self.out
                    .text(serde_json::json!({ "t": "pc_tokens", "allowedTokens": current_token_hashes(app) }))
                    .await;
                let devs = app.state::<App>().db.remote_devices().unwrap_or_default();
                let revoked: Vec<Uuid> = self
                    .sessions
                    .iter()
                    .filter(|(_, sess)| !devs.iter().any(|d| d.id == sess.device_id.to_string()))
                    .map(|(vid, _)| *vid)
                    .collect();
                for vid in revoked {
                    self.drop_viewer(vid).await;
                }
                if devs.is_empty() && !pairing_open() {
                    return self.leave().await;
                }
                self.arm_offline_alerts().await;
                let pc_name = pc_name(app);
                for (vid, sess) in &mut self.sessions {
                    let Some(d) = devs.iter().find(|d| d.id == sess.device_id.to_string()) else { continue };
                    if sess.role != d.role {
                        remote_input::release_owner(*vid);
                    }
                    sess.role = d.role;
                    sess.device_label = d.label.clone();
                    sess.scope = d.scope.clone();
                    sess.reach_now(app, *vid);
                    if !previews_allowed(app, sess.role) {
                        sess.watch(Vec::new(), &preview::FULL);
                    }
                    if sess.confirmed
                        && let Some(cipher) = sess.cipher.as_mut()
                    {
                        for ev in dispatch::build_snapshot(app, &pc_name, sess.role, &sess.reach) {
                            send_event_to(&self.out, *vid, cipher, &ev).await;
                        }
                    }
                }
            }
            ControlSignal::PlusToken => {
                if let Some(token) = plus::token(app).filter(|_| self.paid_relay) {
                    self.out.text(serde_json::json!({ "t": "pc_plus", "token": token })).await;
                }
            }
            ControlSignal::Bye { why, until_sent } => {
                if self.arming.armed() {
                    self.out.goodbye(why, Some(until_sent)).await;
                }
            }
            ControlSignal::Pause => {
                remote_input::release_all();
                let vids: Vec<Uuid> = self.sessions.keys().copied().collect();
                for vid in vids {
                    self.forget(vid);
                    self.out.send(kick(vid, Some("paused"))).await;
                }
                if !pairing_open() {
                    return self.leave().await;
                }
                self.arm_offline_alerts().await;
                self.out
                    .text(serde_json::json!({ "t": "pc_tokens", "allowedTokens": current_token_hashes(app) }))
                    .await;
            }
            ControlSignal::Broadcast => {
                if self.broadcast_at.is_none() {
                    self.broadcast_at = Some(Instant::now().max(self.last_broadcast + BROADCAST_EVERY));
                }
            }
        }
        After::Stay
    }
}

pub(super) async fn relay_answers_close<E>(
    from_relay: &mut (impl Stream<Item = std::result::Result<WsMsg, E>> + Unpin),
) -> bool {
    let answer = async {
        while let Some(Ok(msg)) = from_relay.next().await {
            if matches!(msg, WsMsg::Close(_)) {
                return true;
            }
        }
        false
    };
    tokio::time::timeout(CLOSE_ANSWER_MAX, answer).await.unwrap_or(false)
}

pub(super) async fn run_connection(
    app: &AppHandle,
    relay_url: &str,
    identity: &PcIdentity,
    left_armed: &mut Option<ArmedRelay>,
    ctrl_rx: &mut mpsc::UnboundedReceiver<ControlSignal>,
) -> std::result::Result<(), ConnEnd> {
    crate::http::note(relay_url, crate::model::Feature::Remote);
    let connect = tokio::time::timeout(
        CONNECT_TIMEOUT,
        tokio_tungstenite::connect_async_with_config(relay_url, Some(relay_socket_config()), false),
    );
    tokio::pin!(connect);
    let ws = loop {
        tokio::select! {
            done = &mut connect => {
                let (ws, _) = done.map_err(|_| "The relay did not answer in time".to_string())?.map_err(|e| format!("Could not reach relay: {e}"))?;
                break ws;
            }
            sig = ctrl_rx.recv() => {
                if matches!(sig, None | Some(ControlSignal::Reload | ControlSignal::Reconnect | ControlSignal::Pause)) || app.state::<App>().remote.exiting() {
                    return Ok(());
                }
            }
        }
    };
    let (ws_tx, mut ws_rx) = ws.split();
    let (out, mut writer) = Outbound::spawn(ws_tx);

    let paid_relay = plus::on_paid_relay(relay_url);
    let mut hello = pc_hello(identity, &current_token_hashes(app));
    if let Some(token) = plus::token(app).filter(|_| paid_relay) {
        hello["plus"] = token.into();
    }
    out.text(hello).await;

    let open_pair = {
        let s = app.state::<App>();
        let g = s.remote.lock();
        g.pairing
            .as_ref()
            .filter(|p| p.expires_at > now_ms() && matches!(p.stage, PairStage::Open))
            .map(|p| (p.pair_id.clone(), p.manual_code.clone()))
    };
    if let Some((pair_id, manual_code)) = open_pair {
        out.text(serde_json::json!({ "t": "pair_open", "pairId": pair_id, "manualCode": manual_code })).await;
    }

    let (rpc_out_tx, mut rpc_out_rx) = mpsc::unbounded_channel::<(Uuid, Outgoing)>();
    let mut link = Link {
        app,
        identity,
        out,
        sessions: HashMap::new(),
        budgets: HashMap::new(),
        rpc_out_tx,
        broadcast_at: None,
        last_broadcast: Instant::now() - BROADCAST_EVERY,
        pending: PendingClock::new(Instant::now()),
        paid_relay,
        relay_url,
        arming: Arming::default(),
        left_armed,
    };
    let (preview_tx, mut preview_rx) = mpsc::channel::<Vec<EncodedPreview>>(1);
    let mut preview_busy = false;
    let mut last_inbound = Instant::now();
    let mut ping_tick = tokio::time::interval(Duration::from_secs(25));
    let mut metrics_tick = tokio::time::interval(METRICS_EVERY);
    ping_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    metrics_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        publish_watching(app, &link.sessions);
        let preview_due = if preview_busy { None } else { next_preview_at(&mut link.sessions) };
        tokio::select! {
            biased;
            Some(sig) = ctrl_rx.recv() => {
                let after = link.on_signal(sig).await;
                if after == After::Leave && link.arming.armed() && relay_answers_close(&mut ws_rx).await {
                    *link.left_armed = None;
                }
                if after != After::Stay {
                    return Ok(());
                }
            }
            _ = &mut writer => return Err("The relay stopped taking data".into()),
            ws_item = ws_rx.next() => {
                let Some(frame) = ws_item else {
                    return Err("Relay closed connection".into());
                };
                let frame = frame.map_err(|e| e.to_string())?;
                last_inbound = Instant::now();
                match frame {
                    WsMsg::Text(text) => {
                        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&text) {
                            link.on_relay_text(&val).await?;
                        }
                    }
                    WsMsg::Binary(bytes) => {
                        if bytes.len() < BIN_HEADER_LEN + 1 || bytes[0] != BIN_VERSION {
                            continue;
                        }
                        let Ok(vid) = Uuid::from_slice(&bytes[1..17]) else { continue };
                        link.on_frame(vid, &bytes[BIN_HEADER_LEN..]).await;
                        link.flush_snapshots().await;
                    }
                    WsMsg::Ping(p) => link.out.send(WsMsg::Pong(p)).await,
                    WsMsg::Close(_) => return Err("Relay closed socket".into()),
                    _ => {}
                }
            }
            Some((vid, outgoing)) = rpc_out_rx.recv() => {
                if let Some(sess) = link.sessions.get_mut(&vid)
                    && let Some(cipher) = sess.cipher.as_mut()
                {
                    match outgoing {
                        Outgoing::Event(ev) => send_event_to(&link.out, vid, cipher, &ev).await,
                        Outgoing::ScreenshotPart(part) => {
                            if let Ok(ct) = cipher.seal(&part) {
                                link.out.send(wrap_binary(vid, &ct)).await;
                            }
                        }
                    }
                }
            }
            Some(frames) = preview_rx.recv() => {
                preview_busy = false;
                send_previews(&link.out, &mut link.sessions, frames);
            }
            () = tokio::time::sleep_until(link.broadcast_at.unwrap_or_else(Instant::now).into()), if link.broadcast_at.is_some() => {
                link.flush_broadcasts().await;
            }
            _ = ping_tick.tick() => {
                link.out.send(WsMsg::Text(r#"{"t":"ping"}"#.into())).await;
                link.arm_offline_alerts().await;
                let expired = {
                    let s = app.state::<App>();
                    let mut g = s.remote.lock();
                    if g.pairing.as_ref().is_some_and(|p| p.expires_at <= now_ms()) {
                        g.pairing.take()
                    } else {
                        None
                    }
                };
                if let Some(p) = expired {
                    if let Some(joiner) = p.joiner {
                        send_pair_mode(&app.state::<App>().remote, &p.pair_id, joiner, "expired");
                    }
                    link.out.text(serde_json::json!({"t": "pair_close", "pairId": p.pair_id})).await;
                    emit_changed(app);
                    if is_paused(app) || app.state::<App>().db.remote_devices().map(|d| d.is_empty()).unwrap_or(true) {
                        link.out.close().await;
                        return Ok(());
                    }
                }
            }
            _ = metrics_tick.tick() => {
                expire_pending_devices(app, &mut link.pending);
                let now = Instant::now();
                let quiet: Vec<Uuid> = link.sessions.iter().filter(|(_, s)| now.duration_since(s.last_rx) > VIEWER_SILENCE).map(|(vid, _)| *vid).collect();
                for vid in quiet {
                    log::info!("remote: viewer {vid} went quiet; dropping its session");
                    link.drop_viewer(vid).await;
                }
                link.flush_snapshots().await;
                if link.sessions.values().any(|s| s.confirmed) {
                    link.broadcast(|reach| dispatch::metrics_events(app, reach)).await;
                }
            }
            () = tokio::time::sleep_until((last_inbound + RELAY_SILENCE).into()) => {
                return Err("The relay stopped answering".into());
            }
            () = tokio::time::sleep_until(preview_due.unwrap_or_else(Instant::now).into()), if preview_due.is_some() => {
                if crate::session::locked() {
                    let paused = Instant::now();
                    link.sessions.values_mut().flat_map(|s| s.preview_flows.values_mut()).for_each(|f| f.tried(paused, 1));
                    continue;
                }
                let jobs = due_previews(app, &mut link.sessions);
                if !jobs.is_empty() {
                    preview_busy = true;
                    let tx = preview_tx.clone();
                    tauri::async_runtime::spawn(async move {
                        let frames = tokio::task::spawn_blocking(move || encode_previews(jobs)).await.unwrap_or_default();
                        let _ = tx.send(frames).await;
                    });
                }
            }
        }
    }
}

fn expire_pending_devices(app: &AppHandle, clock: &mut PendingClock) {
    let expired = clock.spend(&app.state::<App>().db, Instant::now(), !is_paused(app));
    for label in &expired {
        log::info!("remote: device {label:?} never connected after pairing; removed");
        let _ = app.emit("remote://pairing", serde_json::json!({ "outcome": "expired", "label": label }));
    }
    if !expired.is_empty() {
        app.state::<App>().remote.send_ctrl(ControlSignal::SyncTokens);
        emit_changed(app);
    }
}
