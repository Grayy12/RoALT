use tauri::{AppHandle, Manager};
use uuid::Uuid;

use super::pairing::qr_url;
use super::{ControlSignal, PairStage, effective_pc_name, emit_changed, plus, schedule, validate_relay_url};
use crate::App;
use crate::commands::now_ms;
use crate::error::{AppError, Result};
use crate::model::{RemoteDevice, RemotePairPending, RemotePairSession, RemotePlan, RemoteRole, RemoteStatus};
use crate::remote::schedule::ScheduleState;
use crate::remote::scope::Scope;

pub fn status(app: &AppHandle) -> Result<RemoteStatus> {
    let s = app.state::<App>();
    let settings = s.db.settings()?;
    let relay_url =
        validate_relay_url(&settings.remote.relay_url).unwrap_or_else(|_| settings.remote.relay_url.clone());
    let rows = s.db.remote_devices()?;
    let pending = s.db.remote_pending_ids()?;
    let pushes = s.db.remote_device_pushes()?;
    let (state, plan, offline_alerts) = {
        let g = s.remote.lock();
        (g.state, g.plan, g.offline_alerts)
    };
    let plus = plus::status(&s, &relay_url, state, plan)?;
    let planned = schedule::launches(&s.db)?.into_iter().filter(|l| l.state == ScheduleState::Waiting).collect();
    let g = s.remote.lock();

    let connected_ids: Vec<Uuid> = g.connected_viewers.values().copied().collect();
    let devices = rows
        .into_iter()
        .map(|r| {
            let connected = Uuid::parse_str(&r.id).is_ok_and(|u| connected_ids.contains(&u));
            RemoteDevice {
                pending: pending.contains(&r.id),
                push: pushes.iter().any(|(id, ..)| *id == r.id),
                id: r.id,
                label: r.label,
                role: r.role,
                groups: r.scope.groups(),
                created_at: r.created_at,
                last_seen_at: r.last_seen_at,
                connected,
            }
        })
        .collect();

    let pairing = g.pairing.as_ref().filter(|p| p.expires_at > now_ms()).map(|p| RemotePairSession {
        pair_id: p.pair_id.clone(),
        qr_url: qr_url(&relay_url, &p.pair_id, &p.qr_secret),
        manual_code: p.manual_code.clone(),
        expires_at: p.expires_at,
        pending: match (&p.stage, p.joiner) {
            (PairStage::Pending(m), Some(viewer_id)) => Some(RemotePairPending {
                viewer_id: viewer_id.to_string(),
                device_id: m.device_id.to_string(),
                label: m.label.clone(),
                sas: m.sas.clone(),
                approved: false,
            }),
            (PairStage::Approved(a), Some(viewer_id)) => Some(RemotePairPending {
                viewer_id: viewer_id.to_string(),
                device_id: a.row.id.clone(),
                label: a.row.label.clone(),
                sas: a.sas.clone(),
                approved: true,
            }),
            _ => None,
        },
        aborted: matches!(p.stage, PairStage::Aborted),
    });

    Ok(RemoteStatus {
        state: g.state,
        pc_id: g.pc_id.map(|u| u.to_string()),
        pc_name: effective_pc_name(&settings.remote),
        relay_url,
        error: g.error.clone(),
        devices,
        active_viewers: g.connected_viewers.len() as u32,
        watching: g.watching,
        paused: g.paused,
        pairing,
        plus,
        planned,
        offline_alerts,
    })
}

pub fn device_revoke(app: &AppHandle, device_id: &str) -> Result<()> {
    let s = app.state::<App>();
    let label = s.db.remote_device(device_id)?.map(|d| d.label);
    if s.db.remote_device_remove(device_id)? {
        crate::vault::throttle::record(&s.db, crate::model::SecurityEventKind::DeviceRemoved, None, label.as_deref());
    }
    s.remote.send_ctrl(ControlSignal::SyncTokens);
    emit_changed(app);
    Ok(())
}

pub fn device_update(app: &AppHandle, device_id: &str, label: Option<String>, role: Option<RemoteRole>) -> Result<()> {
    let s = app.state::<App>();
    if !s.db.remote_device_update(device_id, label.as_deref(), role)? {
        return Err(AppError::NotFound);
    }
    s.remote.send_ctrl(ControlSignal::SyncTokens);
    emit_changed(app);
    Ok(())
}

pub(super) fn check_scope(s: &App, before: &Scope, next: &Scope) -> Result<()> {
    if !scope_change_allowed(s.remote.plan(), before, next) {
        return Err(AppError::Invalid(tr!(
            "Limiting a device to some accounts needs Remote Plus. Without it you can only take groups away or remove the device."
        )));
    }
    let known = s.db.groups()?;
    if next.groups().is_some_and(|ids| ids.iter().any(|id| !known.iter().any(|g| g.id == *id))) {
        return Err(AppError::NotFound);
    }
    Ok(())
}

pub(super) fn scope_change_allowed(plan: Option<RemotePlan>, before: &Scope, next: &Scope) -> bool {
    before == next || plus::unlocked(plan) || next.is_tighter_than(before)
}

pub fn device_scope(app: &AppHandle, device_id: &str, groups: Option<Vec<i64>>) -> Result<()> {
    let s = app.state::<App>();
    let before = s.db.remote_device(device_id)?.ok_or(AppError::NotFound)?.scope;
    let next = Scope::of(groups);
    check_scope(&s, &before, &next)?;
    if !s.db.remote_device_set_scope(device_id, &next)? {
        return Err(AppError::NotFound);
    }
    s.remote.send_ctrl(ControlSignal::SyncTokens);
    emit_changed(app);
    Ok(())
}
