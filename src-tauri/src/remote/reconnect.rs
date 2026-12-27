use std::time::{Duration, Instant};

use futures_util::{FutureExt, SinkExt, StreamExt};
use tauri::{AppHandle, Manager};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message as WsMsg;

use super::connection::{ConnEnd, run_connection};
use super::pairing::{pairing_open, strand_joined_pairing};
use super::{
    ControlSignal, emit_changed, offline, pc_hello, relay_identity, relay_socket_config, set_state, validate_relay_url,
};
use crate::App;
use crate::model::RemoteState;
use crate::remote::crypto::PcIdentity;
use crate::vault::master::random_bytes;

const TAKE_BACK_MAX: Duration = Duration::from_secs(10);
const TAKE_BACK_AGAIN: Duration = Duration::from_secs(30);
const TAKE_BACK_TRIES: u8 = 30;

fn upgrade_required() -> String {
    tr!("This RoALT version is too old for Remote. Update RoALT to use Remote again.")
}

fn forget_legacy_relay(s: &App) {
    let _change = s.db.settings_change();
    let stored =
        s.db.setting_value("settings").ok().flatten().filter(|json| json.contains(crate::model::LEGACY_RELAY_URL));
    if let Some(settings) = stored.and_then(|json| serde_json::from_str::<crate::model::Settings>(&json).ok())
        && let Err(e) = s.db.save_settings(&settings)
    {
        log::warn!("remote: could not update the stored relay address: {e}");
    }
}

fn forget_viewers(app: &AppHandle) {
    let s = app.state::<App>();
    let had = {
        let mut g = s.remote.lock();
        let had = !g.connected_viewers.is_empty() || g.watching > 0 || g.plan.is_some();
        g.plan = None;
        g.offline_alerts = None;
        g.connected_viewers.clear();
        g.watching = 0;
        had
    };
    if had {
        emit_changed(app);
        crate::tray::refresh(app);
    }
}

pub(super) fn jittered(cap: Duration) -> Duration {
    let cap_ms = u64::try_from(cap.as_millis()).unwrap_or(u64::MAX).max(1);
    Duration::from_millis(500 + u64::from_le_bytes(random_bytes::<8>()) % cap_ms)
}

pub(super) async fn supervisor(app: AppHandle, mut ctrl_rx: mpsc::UnboundedReceiver<ControlSignal>) {
    forget_legacy_relay(&app.state::<App>());
    let mut backoff = Duration::from_secs(2);
    let mut left_armed: Option<ArmedRelay> = None;

    while !app.state::<App>().remote.exiting() {
        while ctrl_rx.try_recv().is_ok() {}

        let (settings, devices_empty, pairing_active, public_net) = {
            let s = app.state::<App>();
            let st = s.db.settings().unwrap_or_default();
            let empty = s.db.remote_devices().map(|d| d.is_empty()).unwrap_or(true) || s.remote.lock().paused;
            let pairing = s.remote.lock().pairing.as_ref().is_some_and(pairing_open);
            let pub_net = s.network.is_public();
            (st.remote, empty, pairing, pub_net)
        };

        if !settings.enabled {
            set_state(&app, RemoteState::Off, None);
            backoff = Duration::from_secs(2);
            let may_connect = !(settings.block_on_public_network && public_net);
            rest(&app, left_armed.as_mut().filter(|_| may_connect), &mut ctrl_rx).await;
            continue;
        }

        if settings.block_on_public_network && public_net {
            set_state(&app, RemoteState::PausedPublic, None);
            backoff = Duration::from_secs(2);
            wait_for_wake(&app, &mut ctrl_rx).await;
            continue;
        }

        if devices_empty && !pairing_active {
            set_state(&app, RemoteState::Idle, None);
            backoff = Duration::from_secs(2);
            rest(&app, left_armed.as_mut(), &mut ctrl_rx).await;
            continue;
        }

        let relay_url = match validate_relay_url(&settings.relay_url) {
            Ok(u) => u,
            Err(e) => {
                set_state(&app, RemoteState::Error, Some(e.message()));
                wait_for_wake(&app, &mut ctrl_rx).await;
                continue;
            }
        };

        let identity = match relay_identity(&app.state::<App>(), &relay_url) {
            Ok(id) => id,
            Err(e) => {
                set_state(&app, RemoteState::Error, Some(e.message()));
                tokio::time::sleep(jittered(backoff)).await;
                continue;
            }
        };
        app.state::<App>().remote.lock().pc_id = Some(identity.pc_id);
        set_state(&app, RemoteState::Connecting, None);
        if let Some(mut old) = left_armed.take_if(|relay| relay.url != relay_url).filter(|relay| relay.tries_left > 0) {
            let app = app.clone();
            tokio::spawn(async move { old.take_back(&app).await });
        }

        let started = Instant::now();
        let ended = run_connection(&app, &relay_url, &identity, &mut left_armed, &mut ctrl_rx).await;
        crate::instances::remote_input::release_all();
        forget_viewers(&app);
        strand_joined_pairing(&app);
        match ended {
            Ok(()) => {
                backoff = Duration::from_secs(2);
            }
            Err(ConnEnd::Upgrade) => {
                log::warn!("remote: the relay wants a newer RoALT");
                set_state(&app, RemoteState::Error, Some(upgrade_required()));
                wait_for_wake(&app, &mut ctrl_rx).await;
            }
            Err(ConnEnd::Failed(msg)) => {
                log::info!("remote: relay disconnected: {msg}");
                set_state(&app, RemoteState::Error, Some(msg));
                if started.elapsed() > Duration::from_secs(30) {
                    backoff = Duration::from_secs(10);
                }
                while ctrl_rx.try_recv().is_ok() {}
                let _ = app.state::<App>().remote.wake.notified().now_or_never();
                tokio::select! {
                    _ = tokio::time::sleep(jittered(backoff)) => {}
                    _ = wait_for_wake(&app, &mut ctrl_rx) => {}
                }
                backoff = (backoff * 2).min(Duration::from_secs(60));
            }
        }
    }
}

async fn rest(
    app: &AppHandle,
    left_armed: Option<&mut ArmedRelay>,
    ctrl_rx: &mut mpsc::UnboundedReceiver<ControlSignal>,
) {
    let Some(relay) = left_armed.filter(|relay| relay.tries_left > 0) else { return wait_for_wake(app, ctrl_rx).await };
    tokio::select! {
        () = relay.take_back(app) => {}
        () = wait_for_wake(app, ctrl_rx) => return,
    }
    tokio::select! {
        () = tokio::time::sleep(TAKE_BACK_AGAIN), if relay.tries_left > 0 => {}
        () = wait_for_wake(app, ctrl_rx) => {}
    }
}

async fn wait_for_wake(app: &AppHandle, ctrl_rx: &mut mpsc::UnboundedReceiver<ControlSignal>) {
    let s = app.state::<App>();
    tokio::select! {
        _ = s.remote.wake.notified() => {}
        _ = ctrl_rx.recv() => {}
    }
}

pub(super) struct ArmedRelay {
    url: String,
    identity: PcIdentity,
    tries_left: u8,
}

impl ArmedRelay {
    pub(super) fn new(url: &str, identity: &PcIdentity) -> Self {
        Self { url: url.to_owned(), identity: identity.clone(), tries_left: TAKE_BACK_TRIES }
    }

    pub(super) async fn visit(&self) -> Option<serde_json::Value> {
        let (mut ws, _) =
            tokio_tungstenite::connect_async_with_config(&self.url, Some(relay_socket_config()), false).await.ok()?;
        ws.send(WsMsg::Text(pc_hello(&self.identity, &[]).to_string().into())).await.ok()?;
        while let Some(Ok(msg)) = ws.next().await {
            let WsMsg::Text(text) = msg else { continue };
            let said = serde_json::from_str::<serde_json::Value>(&text).ok().filter(|said| said["t"] == "pc_ready");
            if said.is_some() {
                let _ = ws.close(None).await;
                return said;
            }
        }
        None
    }

    async fn take_back(&mut self, app: &AppHandle) {
        if let Some(ready) = tokio::time::timeout(TAKE_BACK_MAX, self.visit()).await.ok().flatten() {
            self.tries_left = 0;
            offline::back_online(app, self.identity.pc_id, &ready);
        } else {
            self.tries_left = self.tries_left.saturating_sub(1);
            log::info!("remote: could not take back the offline alerts; one may still be sent");
        }
    }
}
