use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::Ordering;
use std::time::Duration;

use axum::extract::{ConnectInfo, State, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use tracing::{info, warn};

use super::connection::handle_socket;
use super::{MAX_WS_MESSAGE, RelayState};

const WS_BUFFER: usize = 16 * 1024;
const DASHBOARD_ORIGIN: &str = "https://remote.roalt.dev";

impl RelayState {
    pub(super) fn client_ip(&self, peer: IpAddr, headers: &HeaderMap) -> IpAddr {
        let peer = peer.to_canonical();
        let forwarded =
            headers.get("x-real-ip").and_then(|v| v.to_str().ok()).and_then(|s| s.trim().parse::<IpAddr>().ok());
        let Some(forwarded) = forwarded else {
            return peer;
        };
        if peer.is_loopback() || self.config.trusted_proxies.contains(&peer) {
            return forwarded.to_canonical();
        }
        if !self.warned_untrusted_proxy.swap(true, Ordering::Relaxed) {
            warn!(%peer, "ignoring X-Real-IP from an untrusted peer; list the proxy in RELAY_TRUSTED_PROXIES");
        }
        peer
    }
}

pub(super) fn origin_allowed(origin: &str) -> bool {
    if origin == DASHBOARD_ORIGIN {
        return true;
    }
    let Some(authority) = origin.strip_prefix("https://").or_else(|| origin.strip_prefix("http://")) else {
        return false;
    };
    let host = match authority.split_once(':') {
        Some((host, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => host,
        Some(_) => return false,
        None => authority,
    };
    host == "localhost" || host == "127.0.0.1"
}

pub fn router(state: RelayState) -> Router {
    Router::new().route("/healthz", get(healthz)).route("/ws/remote", get(ws_handler)).with_state(state)
}

async fn healthz(State(state): State<RelayState>) -> impl IntoResponse {
    let (pcs, viewers, pair_rooms) = state.stats();
    Json(serde_json::json!({
        "ok": true,
        "pcs": pcs,
        "viewers": viewers,
        "pairRooms": pair_rooms,
        "connections": state.connections(),
        "queuedBytes": state.queued_bytes(),
        "controlBytes": state.control_bytes(),
        "armedPcs": state.armed().0,
    }))
}

async fn ws_handler(
    State(state): State<RelayState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    if headers.get(header::ORIGIN).is_some_and(|o| {
        !o.to_str().is_ok_and(|o| origin_allowed(o) || state.config.allowed_origins.iter().any(|a| a == o))
    }) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let ip = state.client_ip(addr.ip(), &headers);
    let guard = match state.admit(ip) {
        Ok(guard) => guard,
        Err(status) => return status.into_response(),
    };
    ws.max_message_size(MAX_WS_MESSAGE)
        .max_frame_size(MAX_WS_MESSAGE)
        .read_buffer_size(WS_BUFFER)
        .write_buffer_size(WS_BUFFER)
        .max_write_buffer_size(2 * MAX_WS_MESSAGE)
        .on_upgrade(move |socket| handle_socket(socket, state, guard))
}

pub fn spawn_sweeper(state: RelayState) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(30));
        loop {
            tick.tick().await;
            state.sweep_expired();
        }
    });
}

pub fn spawn_alerts(state: &RelayState) {
    let pcs = state.pcs.clone();
    tokio::spawn(state.alerts.clone().run(move |pc_id| pcs.contains_key(&pc_id)));
}

pub async fn serve(addr: SocketAddr, state: RelayState) -> std::io::Result<()> {
    spawn_sweeper(state.clone());
    spawn_alerts(&state);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    info!(
        %addr,
        max_connections = state.config.max_connections,
        max_connections_per_ip = state.config.max_connections_per_ip,
        trusted_proxies = ?state.config.trusted_proxies,
        "roalt-remote-relay listening"
    );
    axum::serve(listener, router(state).into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(async {
            #[cfg(unix)]
            {
                let mut term =
                    tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("SIGTERM handler");
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = term.recv() => {}
                }
            }
            #[cfg(not(unix))]
            let _ = tokio::signal::ctrl_c().await;
            warn!("shutting down roalt-remote-relay");
        })
        .await
}
