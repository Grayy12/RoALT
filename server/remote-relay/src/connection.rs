use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::ws::{Message, WebSocket};
use futures_util::StreamExt;
use tracing::debug;
use uuid::Uuid;

use super::alerts::{Goodbye, Source};
use super::outbox::{message_len, write_loop};
use super::pairing::{extend_pair_room, remove_owned_pair_room, sanitize_pair_id};
use super::plus::Tier;
use super::protocol::{ClientMsg, ServerMsg, err};
use super::rate_limit::{Bucket, inflow_charge, inflow_wait};
use super::subscriptions::{admit_waiting, detach_viewer_from_pc, mark_kicked, unindex_subscriber};
use super::{
    BIN_VERSION, Conn, ConnGuard, Flow, MAX_PAIR_DATA, MAX_PC_FRAME, MAX_TEXT_FRAME, MAX_VIEWER_FRAME, MIN_PROTO,
    Outbox, RelayState, Role, ViewerEntry,
};

const BIN_HEADER_LEN: usize = 17;
const MISROUTE_WINDOW: Duration = Duration::from_secs(10);
const MISROUTE_MAX: u32 = 64;
const RATE_ERR_INTERVAL: Duration = Duration::from_secs(1);
const KICK_REASONS: [&str; 2] = ["paused", "device_sessions"];

pub(super) async fn handle_socket(socket: WebSocket, state: RelayState, guard: ConnGuard) {
    let cfg = state.config.clone();
    let (sink, mut stream) = socket.split();
    let (outbox, rx) = Outbox::new(&state, guard.seat.clone());
    let lanes = outbox.lanes.clone();
    let mut writer = tokio::spawn(write_loop(sink, rx, cfg.write_timeout, cfg.queue_age_limit));
    let opened = Instant::now();
    let mut conn = Conn {
        id: Uuid::new_v4(),
        role: Role::Unregistered,
        outbox,
        ip: guard.ip,
        prefix: guard.prefix,
        net: guard.net,
        bucket: Bucket::new(cfg.viewer_rate),
        groups: guard.seat.groups.clone(),
        control: Bucket::new(cfg.control_rate),
        last_rate_err: None,
        misroutes: (opened, 0),
        open_pair: None,
        joined_rooms: HashSet::new(),
        paid_until: None,
        tier: None,
        said_off: false,
    };
    let mut last_inbound = opened;
    let mut purposeless_since: Option<Instant> = None;
    let mut purposeful: Option<bool> = None;
    let mut ping = tokio::time::interval_at((opened + cfg.ping_interval).into(), cfg.ping_interval);
    let mut writer_done = false;

    loop {
        let mut deadline = last_inbound + cfg.idle_timeout;
        match conn.role {
            Role::Unregistered => deadline = deadline.min(opened + cfg.registration_timeout),
            Role::Viewer | Role::Pc { .. } if !*purposeful.get_or_insert_with(|| conn.has_purpose(&state)) => {
                let since = *purposeless_since.get_or_insert_with(Instant::now);
                deadline = deadline.min(since + cfg.purposeless_timeout);
            }
            _ => purposeless_since = None,
        }
        tokio::select! {
            _ = &mut writer => {
                writer_done = true;
                break;
            }
            _ = ping.tick() => {
                conn.outbox.control(Message::Ping(Bytes::new()));
                conn.recheck_tier(&state);
                purposeful = None;
            }
            () = lanes.purpose.notified() => purposeful = None,
            () = tokio::time::sleep_until(deadline.into()) => {
                let idle = Instant::now() >= last_inbound + cfg.idle_timeout;
                if idle || matches!(conn.role, Role::Unregistered) {
                    break;
                }
                if purposeless_since.is_some() && !conn.has_purpose(&state) {
                    conn.outbox.json(&err("no_purpose"));
                    break;
                }
                purposeless_since = None;
                purposeful = None;
            }
            next = stream.next() => {
                let Some(Ok(msg)) = next else { break };
                if matches!(msg, Message::Text(_) | Message::Binary(_)) {
                    last_inbound = Instant::now();
                    lanes.hear();
                }
                conn.throttle(message_len(&msg)).await;
                if conn.on_message(&state, msg) == Flow::Close {
                    break;
                }
            }
        }
    }

    cleanup(&state, &conn);
    conn.outbox.close();
    drop(conn);
    if !writer_done && tokio::time::timeout(cfg.write_timeout, &mut writer).await.is_err() {
        writer.abort();
    }
    drop(guard);
}

impl Conn {
    async fn throttle(&mut self, len: usize) {
        loop {
            let now = Instant::now();
            let mut wait = self.bucket.wait_at(len, now);
            if wait.is_zero() {
                wait = inflow_wait(&self.groups, len, now);
            }
            if wait.is_zero() {
                inflow_charge(&self.groups, len, now);
                self.bucket.take_at(len, now);
                return;
            }
            self.rate_limited(now);
            tokio::time::sleep(wait.max(Duration::from_millis(1))).await;
        }
    }

    fn rate_limited(&mut self, now: Instant) {
        if self.last_rate_err.is_none_or(|t| now.duration_since(t) >= RATE_ERR_INTERVAL) {
            self.last_rate_err = Some(now);
            self.outbox.notice("rate_limited");
        }
    }

    pub(super) fn control_allowed(&mut self) -> bool {
        let ok = self.control.take(0);
        if !ok {
            self.rate_limited(Instant::now());
        }
        ok
    }

    fn has_purpose(&self, state: &RelayState) -> bool {
        let room_held =
            self.open_pair.as_ref().is_some_and(|id| state.pair_rooms.get(id).is_some_and(|r| r.pc_conn_id == self.id));
        if let Role::Pc { pc_id } = self.role {
            return room_held
                || state.pcs.get(&pc_id).is_some_and(|pc| pc.conn_id == self.id && !pc.allowed_tokens.is_empty());
        }
        let subscribed = state.viewers.get(&self.id).is_some_and(|v| {
            v.subscriptions.iter().any(|(pc_id, s)| {
                state.pcs.get(pc_id).is_some_and(|pc| {
                    pc.attached_viewers.contains_key(&self.id)
                        || (!s.kicked && pc.allowed_tokens.contains(&s.token_hash))
                })
            })
        });
        subscribed
            || self.joined_rooms.iter().any(|id| state.pair_rooms.get(id).is_some_and(|r| r.viewer_id == Some(self.id)))
    }

    fn misrouted(&mut self) -> Flow {
        let now = Instant::now();
        if now.duration_since(self.misroutes.0) >= MISROUTE_WINDOW {
            self.misroutes = (now, 0);
        }
        self.misroutes.1 += 1;
        if self.misroutes.1 > MISROUTE_MAX { Flow::Close } else { Flow::Continue }
    }

    fn on_message(&mut self, state: &RelayState, msg: Message) -> Flow {
        match msg {
            Message::Text(text) => self.on_text(state, &text),
            Message::Binary(bytes) => self.on_binary(state, &bytes),
            Message::Close(_) => Flow::Close,
            Message::Ping(_) | Message::Pong(_) => Flow::Continue,
        }
    }

    pub(super) fn on_text(&mut self, state: &RelayState, text: &str) -> Flow {
        if text.len() > MAX_TEXT_FRAME {
            self.outbox.notice("frame_too_large");
            return Flow::Continue;
        }
        match serde_json::from_str::<ClientMsg>(text) {
            Ok(msg) => self.on_control(state, msg),
            Err(_) => {
                self.outbox.notice("bad_json");
                Flow::Continue
            }
        }
    }

    fn on_binary(&mut self, state: &RelayState, bytes: &[u8]) -> Flow {
        let max = match self.role {
            Role::Unregistered => return Flow::Close,
            Role::Pc { .. } => MAX_PC_FRAME,
            Role::Viewer => MAX_VIEWER_FRAME,
        };
        if bytes.len() > max {
            self.outbox.notice("frame_too_large");
            return Flow::Continue;
        }
        if bytes.len() < BIN_HEADER_LEN {
            return Flow::Continue;
        }
        if bytes[0] != BIN_VERSION {
            self.outbox.notice("bad_version");
            return Flow::Continue;
        }
        let Ok(target) = Uuid::from_slice(&bytes[1..BIN_HEADER_LEN]) else {
            return Flow::Continue;
        };
        let routed = match self.role {
            Role::Pc { pc_id } => route_to_viewer(state, pc_id, self.id, target, bytes),
            Role::Viewer => route_to_pc(state, self.id, target, bytes),
            Role::Unregistered => false,
        };
        if routed || matches!(self.role, Role::Pc { .. }) { Flow::Continue } else { self.misrouted() }
    }

    pub(super) fn proto_ok(&self, proto: Option<u32>) -> bool {
        let ok = proto.is_some_and(|p| p >= MIN_PROTO);
        if !ok {
            self.outbox.json(&err("upgrade_required"));
        }
        ok
    }

    pub(super) fn ensure_viewer(&mut self, state: &RelayState) {
        if matches!(self.role, Role::Unregistered) {
            state.viewers.insert(
                self.id,
                ViewerEntry {
                    outbox: self.outbox.clone(),
                    subscriptions: HashMap::new(),
                    refused_since: HashMap::new(),
                },
            );
            self.role = Role::Viewer;
        }
    }

    fn on_control(&mut self, state: &RelayState, msg: ClientMsg) -> Flow {
        if msg.throttled(self.role) && !self.control_allowed() {
            if matches!(msg, ClientMsg::Arm { .. }) {
                self.outbox.notice("alerts_refused");
            }
            return Flow::Continue;
        }
        if msg.may_change_purpose() {
            self.outbox.lanes.purpose.notify_one();
        }
        match msg {
            ClientMsg::Ping => {
                self.outbox.json(&ServerMsg::Pong);
                Flow::Continue
            }
            ClientMsg::PcHello(hello) => self.pc_hello(state, hello),
            ClientMsg::PcPlus { token } => self.pc_plus(state, &token),
            ClientMsg::PcTokens { allowed_tokens } => self.pc_tokens(state, allowed_tokens),
            ClientMsg::Arm { first, items } => {
                let from = Source { ip: self.ip, site: self.prefix.unwrap_or(self.net) };
                if let Some(pc_id) = self.registered_pc(state)
                    && self.tier != Some(Tier::Free)
                    && !self.said_off
                    && !state.alerts.arm(pc_id, from, first, items)
                {
                    self.outbox.notice("alerts_refused");
                }
                Flow::Continue
            }
            ClientMsg::Disarm => {
                if let Some(pc_id) = self.registered_pc(state) {
                    state.alerts.disarm(pc_id);
                }
                Flow::Continue
            }
            ClientMsg::Bye { why } => {
                if let Some(pc_id) = self.registered_pc(state) {
                    self.said_off |= why == Goodbye::Off;
                    state.alerts.bye(pc_id, why);
                }
                Flow::Continue
            }
            ClientMsg::PairOpen { pair_id, manual_code } => self.pair_open(state, &pair_id, manual_code.as_deref()),
            ClientMsg::PairClose { pair_id } => {
                if matches!(self.role, Role::Pc { .. })
                    && let Some(pid) = sanitize_pair_id(&pair_id)
                {
                    remove_owned_pair_room(state, &pid, self.id);
                    if self.open_pair.as_deref() == Some(pid.as_str()) {
                        self.open_pair = None;
                        self.outbox.lanes.purpose.notify_one();
                    }
                }
                Flow::Continue
            }
            ClientMsg::PairMsg { pair_id, viewer_id, data } => {
                let Role::Pc { pc_id } = self.role else {
                    return Flow::Continue;
                };
                let Some(pid) = sanitize_pair_id(&pair_id) else {
                    return Flow::Continue;
                };
                if data.len() > MAX_PAIR_DATA {
                    self.outbox.notice("frame_too_large");
                    return Flow::Continue;
                }
                let allowed = state
                    .pair_rooms
                    .get(&pid)
                    .is_some_and(|r| r.pc_id == pc_id && r.pc_conn_id == self.id && r.viewer_id == Some(viewer_id));
                if allowed && let Some(viewer_out) = state.viewers.get(&viewer_id).map(|v| v.outbox.clone()) {
                    viewer_out.payload(&ServerMsg::PairMsg { pair_id: &pid, data: &data });
                }
                Flow::Continue
            }
            ClientMsg::PairExtend { pair_id } => {
                if matches!(self.role, Role::Pc { .. })
                    && let Some(pid) = sanitize_pair_id(&pair_id)
                {
                    extend_pair_room(state, &pid, self.id);
                }
                Flow::Continue
            }
            ClientMsg::KickViewer { viewer_id, code } => {
                let Role::Pc { pc_id } = self.role else {
                    return Flow::Continue;
                };
                let removed = state
                    .pcs
                    .get_mut(&pc_id)
                    .is_some_and(|mut pc| pc.conn_id == self.id && pc.attached_viewers.remove(&viewer_id).is_some());
                if removed {
                    mark_kicked(state, viewer_id, pc_id);
                    let reason = KICK_REASONS.into_iter().find(|r| code.as_deref() == Some(*r));
                    if let Some(viewer_out) = state.viewers.get(&viewer_id).map(|v| v.outbox.clone()) {
                        viewer_out.about(
                            pc_id,
                            &reason.map_or(ServerMsg::PcOffline { pc_id }, |code| ServerMsg::PcErr { pc_id, code }),
                        );
                    }
                    self.outbox.about(viewer_id, &ServerMsg::ViewerLeft { viewer_id });
                    admit_waiting(state, pc_id);
                }
                Flow::Continue
            }
            ClientMsg::PairJoin { pair_id, data, proto } => self.pair_join(state, &pair_id, &data, proto),
            ClientMsg::Subscribe { pcs, proto } => self.subscribe(state, pcs, proto),
            ClientMsg::Unsubscribe { pc_id } => {
                let subscribed =
                    state.viewers.get_mut(&self.id).is_some_and(|mut v| v.subscriptions.remove(&pc_id).is_some());
                if subscribed {
                    self.outbox.lanes.purpose.notify_one();
                    unindex_subscriber(state, pc_id, self.id);
                    detach_viewer_from_pc(state, self.id, pc_id);
                }
                Flow::Continue
            }
        }
    }
}

fn rewrap(source: Uuid, bytes: &[u8]) -> Message {
    let mut out = Vec::with_capacity(bytes.len());
    out.push(BIN_VERSION);
    out.extend_from_slice(source.as_bytes());
    out.extend_from_slice(&bytes[BIN_HEADER_LEN..]);
    Message::Binary(out.into())
}

fn route_to_viewer(state: &RelayState, pc_id: Uuid, conn_id: Uuid, viewer_id: Uuid, bytes: &[u8]) -> bool {
    let attached =
        state.pcs.get(&pc_id).is_some_and(|pc| pc.conn_id == conn_id && pc.attached_viewers.contains_key(&viewer_id));
    let Some(viewer_out) = attached.then(|| state.viewers.get(&viewer_id).map(|v| v.outbox.clone())).flatten() else {
        return false;
    };
    viewer_out.routed(pc_id, rewrap(pc_id, bytes));
    true
}

fn route_to_pc(state: &RelayState, viewer_id: Uuid, pc_id: Uuid, bytes: &[u8]) -> bool {
    let pc_out =
        state.pcs.get(&pc_id).filter(|pc| pc.attached_viewers.contains_key(&viewer_id)).map(|pc| pc.outbox.clone());
    let Some(pc_out) = pc_out else {
        return false;
    };
    pc_out.routed(viewer_id, rewrap(viewer_id, bytes));
    true
}

fn cleanup(state: &RelayState, conn: &Conn) {
    for pair_id in &conn.joined_rooms {
        let pc_id = state.pair_rooms.get_mut(pair_id).and_then(|mut room| {
            (room.viewer_id == Some(conn.id)).then(|| {
                room.viewer_id = None;
                room.pc_id
            })
        });
        if let Some(pc_out) = pc_id.and_then(|pc_id| state.pcs.get(&pc_id).map(|pc| pc.outbox.clone())) {
            pc_out.json(&ServerMsg::PairLeft { pair_id, viewer_id: conn.id });
        }
    }
    match conn.role {
        Role::Pc { pc_id } => {
            if let Some(pair_id) = &conn.open_pair {
                remove_owned_pair_room(state, pair_id, conn.id);
            }
            if let Some((_, pc)) = state.pcs.remove_if(&pc_id, |_, pc| pc.conn_id == conn.id) {
                for viewer_id in pc.attached_viewers.keys() {
                    if let Some(viewer_out) = state.viewers.get(viewer_id).map(|v| v.outbox.clone()) {
                        viewer_out.about(pc_id, &ServerMsg::PcOffline { pc_id });
                    }
                }
                state.alerts.dropped(pc_id);
                debug!(%pc_id, conn_id = %conn.id, "PC disconnected");
            }
        }
        Role::Viewer => {
            if let Some((_, viewer)) = state.viewers.remove(&conn.id) {
                for &pc_id in viewer.subscriptions.keys() {
                    unindex_subscriber(state, pc_id, conn.id);
                    detach_viewer_from_pc(state, conn.id, pc_id);
                }
            }
        }
        Role::Unregistered => {}
    }
}
