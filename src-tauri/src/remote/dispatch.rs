#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;

use serde::Serialize;
use serde_json::{Value, json};
use tauri::{AppHandle, Manager};

use super::protocol::{
    FEATURES, Pages, RemoteAccount, RemoteBulk, RemoteCommand, RemoteEvent, RemoteFavourite, RemoteGroup,
    RemoteInstance, RemotePage, RemotePreviewTarget, RemoteSnapshot, accounts_page, first_page, page_of,
};
use super::schedule::RemotePlanned;
use super::scope::Reach;
use super::shot::{self, Picture};
use super::{account, history, schedule};
use crate::App;
use crate::commands;
use crate::error::AppError;
use crate::instances::remote_input;
use crate::instances::tuner::TunerBrief;
use crate::instances::window::{self, Show};
use crate::model::{
    AccountSummary, BulkProgress, BulkRequest, ClientMetrics, Instance, InstanceState, LaunchInfo, RemoteRole,
    SameServer,
};
use crate::one_at_a_time::OneAtATime;

fn accounts_first_page(app: &AppHandle, reach: &Reach, more: &mut Pages) -> Vec<RemoteAccount> {
    let accounts = app.state::<App>().db.accounts().unwrap_or_default();
    first_page(visible_accounts(&accounts, reach), more, accounts_page)
}

fn visible_accounts(accounts: &[AccountSummary], reach: &Reach) -> Vec<RemoteAccount> {
    accounts
        .iter()
        .filter(|a| reach.account(a.id))
        .map(|a| {
            let mut seen = RemoteAccount::from(a);
            seen.group_ids.retain(|&g| reach.group(g));
            seen
        })
        .collect()
}

fn groups_first_page(app: &AppHandle, reach: &Reach, more: &mut Pages) -> Vec<RemoteGroup> {
    let groups = app.state::<App>().db.groups().unwrap_or_default();
    first_page(groups.iter().filter(|g| reach.group(g.id)).map(Into::into).collect(), more, page_of(RemotePage::Groups))
}

fn instances_first_page(app: &AppHandle, reach: &Reach, more: &mut Pages) -> Vec<RemoteInstance> {
    let s = app.state::<App>();
    let tracker = &s.tracker;
    let fallen: HashSet<String> = tracker.fallen(commands::now_ms()).into_iter().map(|i| i.id).collect();
    let seen = tracker
        .list()
        .iter()
        .filter(|i| reach.account(i.account_id))
        .map(|i| RemoteInstance::of(i, fallen.contains(&i.id)))
        .collect();
    first_page(seen, more, page_of(RemotePage::Instances))
}

fn metrics_first_page(app: &AppHandle, reach: &Reach, more: &mut Pages) -> Vec<ClientMetrics> {
    let s = app.state::<App>();
    let mut metrics = s.metrics.sample(&s.tracker.clients());
    if reach.limited() {
        let mine: HashSet<String> =
            s.tracker.list().into_iter().filter(|i| reach.account(i.account_id)).map(|i| i.id).collect();
        metrics.retain(|m| mine.contains(&m.instance_id));
    }
    first_page(metrics, more, page_of(RemotePage::Metrics))
}

fn bulk_first_page(progress: &BulkProgress, reach: &Reach, more: &mut Pages) -> Option<RemoteBulk> {
    let mut bulk = RemoteBulk::from(progress);
    bulk.items.retain(|i| reach.account(i.account_id));
    if reach.limited() && bulk.items.is_empty() {
        return None;
    }
    bulk.items = first_page(std::mem::take(&mut bulk.items), more, page_of(RemotePage::BulkItems));
    Some(bulk)
}

fn visible_favourites(app: &AppHandle, reach: &Reach) -> Vec<RemoteFavourite> {
    let s = app.state::<App>();
    let all = commands::favourites::favourites_list(app.state::<App>()).unwrap_or_default();
    all.iter()
        .filter(|f| {
            !reach.limited() || commands::favourites::favourite_accounts(&s, f).is_ok_and(|ids| reach.accounts(&ids))
        })
        .map(Into::into)
        .collect()
}

pub fn build_snapshot(app: &AppHandle, pc_name: &str, role: RemoteRole, reach: &Reach) -> Vec<RemoteEvent> {
    let s = app.state::<App>();
    let vault_locked = s.vault.is_locked();
    let windows_locked = crate::session::locked();
    let mut more = Pages::default();
    let accounts = accounts_first_page(app, reach, &mut more);
    let groups = groups_first_page(app, reach, &mut more);
    let favourites = if vault_locked { Vec::new() } else { visible_favourites(app, reach) };
    let favourites = first_page(favourites, &mut more, page_of(RemotePage::Favourites));
    let instances = instances_first_page(app, reach, &mut more);
    let metrics = metrics_first_page(app, reach, &mut more);
    let system_usage = s.metrics.system();
    let bulk_progress = s.bulk.current().and_then(|p| bulk_first_page(&p, reach, &mut more));
    let shutdown_at = *s.shutdown.lock().unwrap_or_else(|e| e.into_inner());
    let crashes =
        s.db.crashes()
            .unwrap_or_default()
            .iter()
            .filter(|c| reach.account(c.account_id))
            .take(40)
            .map(Into::into)
            .collect();
    let crashes = first_page(crashes, &mut more, page_of(RemotePage::Crashes));

    let data = RemoteSnapshot {
        pc_name: pc_name.to_owned(),
        app_version: env!("CARGO_PKG_VERSION").to_owned(),
        role,
        vault_locked,
        windows_locked,
        accounts,
        groups,
        favourites,
        instances,
        metrics,
        system_usage,
        bulk_progress,
        shutdown_at,
        crashes,
        tuner: tuner_brief(&s, reach),
        plus: s.remote.plan(),
        limited: reach.limited(),
        features: FEATURES.to_vec(),
    };
    more.after(|batch| RemoteEvent::Snapshot { batch, data })
}

fn tuner_brief(s: &App, reach: &Reach) -> Option<TunerBrief> {
    if reach.limited() { None } else { s.tuner.brief() }
}

pub fn accounts_events(app: &AppHandle, reach: &Reach) -> Vec<RemoteEvent> {
    let mut more = Pages::default();
    let accounts = accounts_first_page(app, reach, &mut more);
    let groups = groups_first_page(app, reach, &mut more);
    more.after(|batch| RemoteEvent::AccountsUpdated { batch, accounts, groups })
}

pub fn instances_events(app: &AppHandle, reach: &Reach) -> Vec<RemoteEvent> {
    let mut more = Pages::default();
    let instances = instances_first_page(app, reach, &mut more);
    more.after(|batch| RemoteEvent::InstancesUpdated { batch, instances })
}

pub fn metrics_events(app: &AppHandle, reach: &Reach) -> Vec<RemoteEvent> {
    let s = app.state::<App>();
    let mut more = Pages::default();
    let metrics = metrics_first_page(app, reach, &mut more);
    let (system_usage, windows_locked, vault_locked) =
        (s.metrics.system(), crate::session::locked(), s.vault.is_locked());
    let shutdown_at = *s.shutdown.lock().unwrap_or_else(|e| e.into_inner());
    let (tuner, plus) = (tuner_brief(&s, reach), s.remote.plan());
    more.after(|batch| RemoteEvent::MetricsUpdated {
        batch,
        metrics,
        system_usage,
        windows_locked,
        vault_locked,
        shutdown_at,
        tuner,
        plus,
    })
}

pub fn bulk_events(progress: &BulkProgress, reach: &Reach) -> Vec<RemoteEvent> {
    let mut more = Pages::default();
    let Some(progress) = bulk_first_page(progress, reach, &mut more) else { return Vec::new() };
    more.after(|batch| RemoteEvent::BulkProgress { batch, progress })
}

fn ok_res(req_id: u32, data: Value) -> RemoteEvent {
    RemoteEvent::RpcResult { req_id, ok: true, data: Some(data), error: None, code: None }
}

fn err_res(req_id: u32, code: &str, message: impl Into<String>) -> RemoteEvent {
    RemoteEvent::RpcResult { req_id, ok: false, data: None, error: Some(message.into()), code: Some(code.to_owned()) }
}

fn from_app_err(req_id: u32, e: AppError) -> RemoteEvent {
    let code = match &e {
        AppError::Locked => "vault_locked",
        AppError::NotFound => "not_found",
        AppError::Invalid(_) => "invalid",
        _ => "failed",
    };
    err_res(req_id, code, e.message())
}

enum Touches<'a> {
    Nothing,
    WholePc,
    Accounts(&'a [i64]),
    Client(&'a str),
    Batch(&'a str),
    Favourite { id: i64, accounts: &'a [i64] },
    Crash(i64),
    Planned(i64),
}

fn touches(cmd: &RemoteCommand) -> Touches<'_> {
    use RemoteCommand as C;
    match cmd {
        C::Ping
        | C::RequestSnapshot
        | C::SubscribePreviews { .. }
        | C::PreviewAck { .. }
        | C::TargetParse { .. }
        | C::PushSubscribe { .. }
        | C::PushUnsubscribe
        | C::RejoinCrashed
        | C::ScheduleList => Touches::Nothing,
        C::History { account_id, .. } | C::Playtime { account_id } => Touches::Accounts(account_id.as_slice()),
        C::AccountSettings { account_id } | C::AccountSettingsSet { account_id, .. } => {
            Touches::Accounts(std::slice::from_ref(account_id))
        }
        C::CrashDetail { id } => Touches::Crash(*id),
        C::ScheduleAdd { action, .. } => match action {
            RemotePlanned::Favourite { favourite_id, account_ids, .. } => {
                Touches::Favourite { id: *favourite_id, accounts: account_ids }
            }
            RemotePlanned::Launch { account_ids, .. } => Touches::Accounts(account_ids),
            RemotePlanned::CloseAll => Touches::WholePc,
        },
        C::ScheduleCancel { id: Some(id) } => Touches::Planned(*id),
        C::Launch { account_id, .. } => Touches::Accounts(std::slice::from_ref(account_id)),
        C::BulkLaunch { request } => Touches::Accounts(&request.account_ids),
        C::LaunchFavourite { favourite_id, account_ids, .. } => {
            Touches::Favourite { id: *favourite_id, accounts: account_ids }
        }
        C::BulkCancel { batch_id } => Touches::Batch(batch_id),
        C::InstanceClose { id, .. }
        | C::InstanceMove { id, .. }
        | C::InstanceRejoin { id }
        | C::InstanceSetAntiAfk { id, .. }
        | C::InstanceSetLimits { id, .. }
        | C::InstanceTrim { id }
        | C::InstanceShow { id, .. }
        | C::InstanceMicro { id, .. }
        | C::InstanceStopRelaunch { id }
        | C::Screenshot { id }
        | C::InputTouch { id, .. }
        | C::InputCamera { id, .. }
        | C::InputKey { id, .. }
        | C::WebRtcSignal { instance_id: id, .. } => Touches::Client(id),
        C::InstancesCloseAll
        | C::InstancesShowAll { .. }
        | C::InstancesTile { .. }
        | C::InstancesRetryRelaunch
        | C::PanicKill { .. }
        | C::ShutdownSchedule { .. }
        | C::ShutdownCancel
        | C::ScheduleCancel { id: None } => Touches::WholePc,
    }
}

trait Owners {
    fn client(&self, id: &str) -> Option<i64>;
    fn batch(&self, id: &str) -> Vec<i64>;
    fn favourite(&self, id: i64) -> Option<Vec<i64>>;
    fn crash(&self, id: i64) -> Option<i64>;
    fn planned(&self, id: i64) -> Option<Vec<i64>>;
}

impl Owners for App {
    fn client(&self, id: &str) -> Option<i64> {
        self.tracker.get(id).map(|i| i.account_id)
    }

    fn batch(&self, id: &str) -> Vec<i64> {
        self.bulk
            .current()
            .filter(|p| p.batch_id == id)
            .map(|p| p.items.iter().map(|i| i.account_id).collect())
            .unwrap_or_default()
    }

    fn favourite(&self, id: i64) -> Option<Vec<i64>> {
        let row = self.db.favourites().ok()?.into_iter().find(|f| f.id == id)?;
        commands::favourites::favourite_members(&self.db, &row.account_ids, &row.options).ok()
    }

    fn crash(&self, id: i64) -> Option<i64> {
        self.db.crashes().ok()?.into_iter().find(|c| c.id == id).map(|c| c.account_id)
    }

    fn planned(&self, id: i64) -> Option<Vec<i64>> {
        schedule::accounts_of(&self.db, id)
    }
}

const CRASH_GONE: &str = "RoALT no longer keeps that crash.";

fn outside(owners: &impl Owners, reach: &Reach, cmd: &RemoteCommand) -> Option<(&'static str, &'static str)> {
    const FOREIGN: (&str, &str) = ("out_of_scope", "This device isn't allowed to use that account.");
    if !reach.limited() {
        return None;
    }
    if matches!(cmd, RemoteCommand::AccountSettingsSet { patch, .. } if patch.main.is_some()) {
        return Some((
            "out_of_scope",
            "This device is limited to some accounts, so it can't change which one is MAIN.",
        ));
    }
    match touches(cmd) {
        Touches::Nothing => None,
        Touches::WholePc => {
            Some(("out_of_scope", "This device is limited to some accounts, so it can't do things for the whole PC."))
        }
        Touches::Accounts(ids) => (!reach.accounts(ids)).then_some(FOREIGN),
        Touches::Client(id) => {
            (!owners.client(id).is_some_and(|a| reach.account(a))).then_some(("not_found", "That client is gone."))
        }
        Touches::Crash(id) => {
            (!owners.crash(id).is_some_and(|a| reach.account(a))).then_some(("not_found", CRASH_GONE))
        }
        Touches::Planned(id) => (!owners.planned(id).is_some_and(|ids| reach.alert(&ids)))
            .then_some(("not_found", "That planned launch is gone.")),
        Touches::Batch(id) => {
            let accounts = owners.batch(id);
            if !accounts.iter().any(|&a| reach.account(a)) {
                Some(("not_found", "That batch is over."))
            } else {
                (!reach.accounts(&accounts))
                    .then_some(("out_of_scope", "This batch also starts accounts this device isn't allowed to use."))
            }
        }
        Touches::Favourite { id, accounts } => {
            if !owners.favourite(id).is_some_and(|members| reach.accounts(&members)) {
                Some(("not_found", "That favourite is gone."))
            } else {
                (!reach.accounts(accounts)).then_some(FOREIGN)
            }
        }
    }
}

pub fn visible_previews(
    app: &AppHandle,
    reach: &Reach,
    mut targets: Vec<RemotePreviewTarget>,
) -> Vec<RemotePreviewTarget> {
    if reach.limited() {
        let s = app.state::<App>();
        targets.retain(|t| s.client(&t.instance_id).is_some_and(|a| reach.account(a)));
    }
    targets
}

fn parse_show(raw: &str) -> Option<Show> {
    match raw {
        "focus" => Some(Show::Focus),
        "minimize" => Some(Show::Minimize),
        "restore" => Some(Show::Restore),
        _ => None,
    }
}

#[derive(Clone, Copy)]
pub struct Caller<'a> {
    pub label: &'a str,
    pub device: Option<&'a str>,
}

pub async fn execute(
    app: &AppHandle,
    Caller { label: device_label, device }: Caller<'_>,
    role: RemoteRole,
    reach: &Reach,
    req_id: u32,
    cmd: RemoteCommand,
) -> RemoteEvent {
    if role == RemoteRole::Readonly && !cmd.is_readonly() {
        return err_res(req_id, "readonly", "This paired device has view-only permissions.");
    }
    if let Some((code, why)) = outside(&*app.state::<App>(), reach, &cmd) {
        return err_res(req_id, code, why);
    }

    match cmd {
        RemoteCommand::Ping => ok_res(req_id, json!({ "pong": true })),
        RemoteCommand::RequestSnapshot
        | RemoteCommand::SubscribePreviews { .. }
        | RemoteCommand::PreviewAck { .. }
        | RemoteCommand::PushSubscribe { .. }
        | RemoteCommand::PushUnsubscribe
        | RemoteCommand::Screenshot { .. } => ok_res(req_id, json!({ "ok": true })),
        RemoteCommand::TargetParse { input } => {
            let parsed = commands::launching::target_parse(input);
            ok_res(req_id, json!({ "parsed": parsed }))
        }
        RemoteCommand::Launch { account_id, target, fps_cap } => {
            log::info!("remote ({device_label}): launch account {account_id}");
            match commands::launching::launch(app.clone(), app.state::<App>(), account_id, target, fps_cap).await {
                Ok(info) => ok_res(req_id, json!({ "launch": info })),
                Err(e) => from_app_err(req_id, e),
            }
        }
        RemoteCommand::BulkLaunch { request } => {
            log::info!("remote ({device_label}): bulk launch {} accounts", request.account_ids.len());
            match commands::launching::bulk_launch(app.clone(), request) {
                Ok(batch_id) => ok_res(req_id, json!({ "batchId": batch_id })),
                Err(e) => from_app_err(req_id, e),
            }
        }
        RemoteCommand::LaunchFavourite { favourite_id, account_ids, fps_cap } => {
            log::info!("remote ({device_label}): launch favourite {favourite_id}");
            match launch_favourite(app, reach, favourite_id, account_ids, fps_cap).await {
                Ok(data) => ok_res(req_id, data),
                Err(e) => from_app_err(req_id, e),
            }
        }
        RemoteCommand::BulkCancel { batch_id } => {
            log::info!("remote ({device_label}): cancel bulk {batch_id}");
            match commands::launching::bulk_cancel(app.state::<App>(), batch_id) {
                Ok(()) => ok_res(req_id, json!({ "ok": true })),
                Err(e) => from_app_err(req_id, e),
            }
        }
        RemoteCommand::InstanceClose { id, force } => {
            log::info!("remote ({device_label}): close instance {id} (force={force})");
            match commands::instances::instance_close(app.state::<App>(), id, force).await {
                Ok(()) => ok_res(req_id, json!({ "ok": true })),
                Err(e) => from_app_err(req_id, e),
            }
        }
        RemoteCommand::InstancesCloseAll => {
            log::info!("remote ({device_label}): close all instances");
            match commands::instances::instances_close_all(app.state::<App>()).await {
                Ok(()) => ok_res(req_id, json!({ "ok": true })),
                Err(e) => from_app_err(req_id, e),
            }
        }
        RemoteCommand::InstanceMove { id, target, fps_cap } => {
            log::info!("remote ({device_label}): move/rejoin instance {id}");
            match commands::instances::instance_move(app.clone(), app.state::<App>(), id, target, fps_cap).await {
                Ok(info) => ok_res(req_id, json!({ "launch": info })),
                Err(e) => from_app_err(req_id, e),
            }
        }
        RemoteCommand::InstanceRejoin { id } => {
            log::info!("remote ({device_label}): rejoin instance {id}");
            let Some(inst) = app.state::<App>().tracker.get(&id) else {
                return err_res(req_id, "not_found", "That client is gone.");
            };
            match rejoin(app, inst).await {
                Ok(info) => ok_res(req_id, json!({ "launch": info })),
                Err(e) => from_app_err(req_id, e),
            }
        }
        RemoteCommand::InstanceSetAntiAfk { id, enabled } => {
            match commands::limits::instance_set_anti_afk(app.clone(), app.state::<App>(), id, enabled) {
                Ok(()) => ok_res(req_id, json!({ "ok": true })),
                Err(e) => from_app_err(req_id, e),
            }
        }
        RemoteCommand::InstanceSetLimits { id, limits } => {
            match commands::limits::instance_set_limits(app.clone(), app.state::<App>(), id, limits).await {
                Ok(()) => ok_res(req_id, json!({ "ok": true })),
                Err(e) => from_app_err(req_id, e),
            }
        }
        RemoteCommand::InstanceTrim { id } => {
            match commands::limits::instance_trim(app.clone(), app.state::<App>(), id).await {
                Ok((before, after)) => ok_res(req_id, json!({ "beforeMb": before, "afterMb": after })),
                Err(e) => from_app_err(req_id, e),
            }
        }
        RemoteCommand::InstanceShow { id, what } => {
            let Some(show) = parse_show(&what) else {
                return err_res(req_id, "invalid", "Invalid window action.");
            };
            match commands::client_windows::instance_show(app.state::<App>(), id, show).await {
                Ok(()) => ok_res(req_id, json!({ "ok": true })),
                Err(e) => from_app_err(req_id, e),
            }
        }
        RemoteCommand::InstancesShowAll { what } => {
            let Some(show) = parse_show(&what) else {
                return err_res(req_id, "invalid", "Invalid window action.");
            };
            match commands::client_windows::instances_show_all(app.state::<App>(), show).await {
                Ok(()) => ok_res(req_id, json!({ "ok": true })),
                Err(e) => from_app_err(req_id, e),
            }
        }
        RemoteCommand::InstanceMicro { id, on } => {
            match commands::client_windows::instance_micro(app.clone(), app.state::<App>(), id, on, None).await {
                Ok((w, h)) => ok_res(req_id, json!({ "width": w, "height": h })),
                Err(e) => from_app_err(req_id, e),
            }
        }
        RemoteCommand::InstancesTile { micro } => {
            match commands::client_windows::instances_tile(app.clone(), app.state::<App>(), micro).await {
                Ok(n) => ok_res(req_id, json!({ "tiled": n })),
                Err(e) => from_app_err(req_id, e),
            }
        }
        RemoteCommand::InstanceStopRelaunch { id } => {
            commands::instances::instance_stop_relaunch(app.clone(), app.state::<App>(), id);
            ok_res(req_id, json!({ "ok": true }))
        }
        RemoteCommand::InstancesRetryRelaunch => {
            commands::instances::instances_retry_relaunch();
            ok_res(req_id, json!({ "ok": true }))
        }
        RemoteCommand::PanicKill { confirmed } => {
            if !confirmed {
                return err_res(req_id, "invalid", "Panic kill requires explicit confirmation.");
            }
            log::warn!("remote ({device_label}): PANIC KILL triggered");
            match commands::instances::panic_kill(app.state::<App>()).await {
                Ok(status) => ok_res(req_id, json!({ "multi": status })),
                Err(e) => from_app_err(req_id, e),
            }
        }
        RemoteCommand::ShutdownSchedule { in_secs, close_clients } => {
            log::warn!("remote ({device_label}): schedule PC shutdown in {in_secs}s");
            match commands::timers::shutdown_schedule(
                app.clone(),
                app.state::<App>(),
                None,
                Some(in_secs),
                close_clients,
            ) {
                Ok(at) => ok_res(req_id, json!({ "shutdownAt": at })),
                Err(e) => from_app_err(req_id, e),
            }
        }
        RemoteCommand::ShutdownCancel => {
            log::info!("remote ({device_label}): cancel PC shutdown");
            match commands::timers::shutdown_cancel(app.state::<App>()) {
                Ok(_) => ok_res(req_id, json!({ "shutdownAt": Value::Null })),
                Err(e) => from_app_err(req_id, e),
            }
        }
        RemoteCommand::History { before, account_id, kind } => {
            answer(req_id, "history", history::events(&app.state::<App>(), reach, before, account_id, kind))
        }
        RemoteCommand::Playtime { account_id } => {
            answer(req_id, "days", history::playtime(&app.state::<App>(), reach, account_id))
        }
        RemoteCommand::CrashDetail { id } => {
            let s = app.state::<App>();
            let Some(crash) = s.db.crashes().unwrap_or_default().into_iter().find(|c| c.id == id) else {
                return err_res(req_id, "not_found", CRASH_GONE);
            };
            answer(req_id, "crash", history::crash(&s, role, crash))
        }
        RemoteCommand::AccountSettings { account_id } => {
            answer(req_id, "settings", account::settings(&app.state::<App>(), account_id))
        }
        RemoteCommand::AccountSettingsSet { account_id, patch } => {
            log::info!("remote ({device_label}): change settings of account {account_id}");
            answer(req_id, "settings", account::change(app, account_id, &patch))
        }
        RemoteCommand::RejoinCrashed => {
            log::info!("remote ({device_label}): rejoin everything that crashed");
            answer(req_id, "rejoining", rejoin_fallen(app, reach))
        }
        RemoteCommand::ScheduleList => answer(req_id, "schedules", schedule::list(app, reach)),
        RemoteCommand::ScheduleAdd { in_secs, action } => {
            let Some(device) = device else {
                return err_res(req_id, "invalid", "Only a paired device can plan a launch.");
            };
            log::info!("remote ({device_label}): plan an action in {in_secs} s");
            answer(
                req_id,
                "schedules",
                schedule::add(app, device, in_secs, action).and_then(|()| schedule::list(app, reach)),
            )
        }
        RemoteCommand::ScheduleCancel { id } => {
            log::info!("remote ({device_label}): cancel a planned action");
            let cancelled = id.map_or_else(|| schedule::cancel_close_all(app), |id| schedule::cancel(app, id));
            answer(req_id, "schedules", cancelled.and_then(|()| schedule::list(app, reach)))
        }
        RemoteCommand::InputTouch { .. } | RemoteCommand::InputKey { .. } | RemoteCommand::InputCamera { .. } => {
            input(app, uuid::Uuid::nil(), uuid::Uuid::nil(), role, reach, req_id, cmd)
        }
        RemoteCommand::WebRtcSignal { .. } => {
            err_res(req_id, "not_implemented", "Live WebRTC interactive control is planned for Phase 2.")
        }
    }
}

pub async fn screenshot(
    app: &AppHandle,
    device_label: &str,
    reach: &Reach,
    req_id: u32,
    id: String,
) -> (RemoteEvent, Vec<Vec<u8>>) {
    let s = app.state::<App>();
    let pid = s.tracker.window_pid(&id);
    if let Some((code, why)) = outside(&*s, reach, &RemoteCommand::Screenshot { id }) {
        return (err_res(req_id, code, why), Vec::new());
    }
    log::info!("remote ({device_label}): screenshot");
    let taken = match pid.filter(|_| !crate::session::locked()) {
        Some(pid) => commands::blocking(move || {
            let full = window::screenshot(pid, shot::WAIT)?.thumb;
            Picture::of(full.width, full.height, &full.rgba, shot::MAX_SHOT)
        })
        .await
        .ok()
        .flatten(),
        None => None,
    };
    match taken {
        Some(picture) => (ok_res(req_id, json!({ "screenshot": picture.info() })), picture.parts(req_id)),
        None => (err_res(req_id, "no_picture", "This client has no picture right now."), Vec::new()),
    }
}

fn answer<T: Serialize>(req_id: u32, name: &str, result: Result<T, AppError>) -> RemoteEvent {
    match result {
        Ok(data) => ok_res(req_id, json!({ name: data })),
        Err(e) => from_app_err(req_id, e),
    }
}

async fn rejoin(app: &AppHandle, inst: Instance) -> Result<LaunchInfo, AppError> {
    let target = inst.return_target();
    if inst.state == InstanceState::Exited {
        commands::launching::launch(app.clone(), app.state::<App>(), inst.account_id, target, inst.fps_cap).await
    } else {
        commands::instances::instance_move(app.clone(), app.state::<App>(), inst.id, target, None).await
    }
}

static REJOINING_FALLEN: AtomicBool = AtomicBool::new(false);

fn rejoin_fallen(app: &AppHandle, reach: &Reach) -> Result<usize, AppError> {
    let s = app.state::<App>();
    commands::unlocked(&s)?;
    let ids: Vec<String> = s
        .tracker
        .fallen(commands::now_ms())
        .into_iter()
        .filter(|i| reach.account(i.account_id))
        .map(|i| i.id)
        .collect();
    if ids.is_empty() {
        return Err(AppError::Invalid("Nothing to rejoin.".into()));
    }
    s.bulk.check_single_launch()?;
    let running = OneAtATime::start(&REJOINING_FALLEN)
        .ok_or_else(|| AppError::Invalid("This PC is already rejoining them.".into()))?;
    let (count, kills, app) = (ids.len(), s.bulk.kills(), app.clone());
    tauri::async_runtime::spawn(async move {
        let _running = running;
        let s = app.state::<App>();
        for id in ids {
            if s.bulk.kills() != kills {
                return;
            }
            let Some(inst) = s.tracker.fallen(commands::now_ms()).into_iter().find(|i| i.id == id) else { continue };
            let account = inst.account_id;
            if let Err(e) = rejoin(&app, inst).await {
                log::warn!("remote: account {account} not rejoined: {}", e.message());
            }
        }
    });
    Ok(count)
}

pub(super) async fn launch_favourite(
    app: &AppHandle,
    reach: &Reach,
    favourite_id: i64,
    account_ids: Vec<i64>,
    fps_cap: Option<u32>,
) -> Result<Value, AppError> {
    let s = app.state::<App>();
    let row = s.db.favourites()?.into_iter().find(|f| f.id == favourite_id).ok_or(AppError::NotFound)?;
    let fav = commands::favourites::favourite_of(&s, row)?;
    let ids = if account_ids.is_empty() { commands::favourites::favourite_accounts(&s, &fav)? } else { account_ids };
    let fps_cap = fps_cap.or(fav.options.fps_cap);
    if !ids.is_empty() && !reach.limited() {
        commands::favourites::apply_favourite_profile(app, fav.options.profile.as_ref())?;
    }
    match ids.as_slice() {
        [] => Err(AppError::Invalid("This favourite has no accounts. Select accounts first.".into())),
        [one] => Ok(
            json!({ "launch": commands::launching::launch(app.clone(), app.state::<App>(), *one, fav.target, fps_cap).await? }),
        ),
        _ => {
            let request = BulkRequest {
                account_ids: ids,
                target: fav.target,
                delay_ms: s.db.settings()?.launch_delay_ms,
                same_server: fav.options.same_server.unwrap_or(SameServer::Off),
                fps_cap,
            };
            Ok(json!({ "batchId": commands::launching::bulk_launch(app.clone(), request)? }))
        }
    }
}

pub fn is_release(cmd: &RemoteCommand) -> bool {
    match cmd {
        RemoteCommand::InputKey { down, .. } => !down,
        RemoteCommand::InputTouch { what, .. } | RemoteCommand::InputCamera { what, .. } => what == "up",
        _ => false,
    }
}

pub fn input(
    app: &AppHandle,
    owner: uuid::Uuid,
    device: uuid::Uuid,
    role: RemoteRole,
    reach: &Reach,
    req_id: u32,
    cmd: RemoteCommand,
) -> RemoteEvent {
    use crate::instances::remote_input::{self as ri, Phase};
    let release = is_release(&cmd);
    if release {
        if role == RemoteRole::Readonly {
            return ok_res(req_id, json!({ "ok": true }));
        }
    } else {
        if role == RemoteRole::Readonly {
            return err_res(req_id, "readonly", "This paired device has view-only permissions.");
        }
        if crate::session::locked() {
            return err_res(
                req_id,
                "windows_locked",
                "Windows is locked on the PC: it takes no input until it is unlocked.",
            );
        }
        if let Some((code, why)) = outside(&*app.state::<App>(), reach, &cmd) {
            return err_res(req_id, code, why);
        }
    }
    if let RemoteCommand::InputKey { id, code, down, repeat } = cmd {
        let Some(key) = ri::MoveKey::parse(&code) else {
            return err_res(req_id, "invalid", "Only the movement keys can be held.");
        };
        let Some(client) = input_client(&app.state::<App>().tracker, &id, release) else {
            return err_res(req_id, "not_found", "That client has no window.");
        };
        return queued(req_id, ri::key(owner, device, client, key, down, repeat));
    }
    let (id, touch, x, y, what) = match cmd {
        RemoteCommand::InputTouch { id, touch, x, y, what } => (id, Some(touch), x, y, what),
        RemoteCommand::InputCamera { id, x, y, what } => (id, None, x, y, what),
        _ => return err_res(req_id, "invalid", "Not an input command."),
    };
    let phase = match what.as_str() {
        "down" => Phase::Down,
        "move" => Phase::Move,
        "up" => Phase::Up,
        _ => return err_res(req_id, "invalid", "Invalid touch action."),
    };
    if !x.is_finite() || !y.is_finite() {
        return err_res(req_id, "invalid", "Invalid touch position.");
    }
    let Some(client) = input_client(&app.state::<App>().tracker, &id, release) else {
        return err_res(req_id, "not_found", "That client has no window.");
    };
    let sent = match touch {
        Some(finger) => ri::touch(owner, device, client, finger, x, y, phase),
        None => ri::camera_drag(owner, device, client, x, y, phase),
    };
    queued(req_id, sent)
}

fn input_client(tracker: &crate::instances::Tracker, id: &str, release: bool) -> Option<remote_input::Client> {
    if release { Some(remote_input::Client::NONE) } else { tracker.window_client(id) }
}

fn queued(req_id: u32, sent: bool) -> RemoteEvent {
    if sent {
        ok_res(req_id, json!({ "ok": true }))
    } else {
        err_res(req_id, "busy", "The PC is still working through your earlier input. Try again.")
    }
}
