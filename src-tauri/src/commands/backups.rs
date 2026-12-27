use std::path::Path;
use std::time::Duration;

use tauri::{AppHandle, Manager, State};

use super::favourites::favourite_of;
use super::settings::set_settings_on_main;
use super::{
    FAVOURITE_AAD, accounts_changed, blocking, check_fps, check_group_defaults, normalize_cookie, now_ms, reauth,
    stored_cookie, timetable, unlocked,
};
use crate::App;
use crate::error::{AppError, Result};
use crate::model::*;
use crate::remote::plus;
use crate::storage::{AccountMeta, NewAccount};
use crate::timetable::LocalTime;
use crate::vault::backup::{self, BackupAccount, BackupGroup, BackupPayload};
use crate::vault::{cookie_aad, throttle};

const MIN_BACKUP_PASSWORD: usize = 12;

#[tauri::command]
pub async fn backup_export(
    app: AppHandle,
    s: State<'_, App>,
    path: String,
    password: String,
    current_password: Option<String>,
) -> Result<u32> {
    if password.chars().count() < MIN_BACKUP_PASSWORD {
        return Err(AppError::Invalid(tr!(
            "Use at least {min} characters for the backup password.",
            min = MIN_BACKUP_PASSWORD
        )));
    }
    reauth(&app, &s, current_password, &export_prompt()).await?;
    let payload = backup_payload(&s)?;
    let count = payload.accounts.len() as u32;
    blocking(move || backup::write(Path::new(&path), &password, &payload)).await??;
    throttle::record(&s.db, SecurityEventKind::BackupExported, None, Some(&count.to_string()));
    Ok(count)
}

fn export_prompt() -> String {
    tr!("Confirm it's you to export your Roblox accounts.")
}

pub(crate) fn backup_payload(s: &App) -> Result<BackupPayload> {
    let groups = s.db.groups()?;
    let name_of = |gid: i64| groups.iter().find(|g| g.id == gid).map(|g| g.name.clone());
    let mut accounts = Vec::new();
    let mut user_of = std::collections::HashMap::new();
    for a in s.db.accounts()? {
        user_of.insert(a.id, a.user_id);
        let cookie = stored_cookie(s, a.id)?;
        accounts.push(BackupAccount {
            user_id: a.user_id,
            username: a.username,
            display_name: a.display_name,
            alias: a.alias,
            notes: a.notes,
            favourite: a.favourite,
            sort_order: a.sort_order,
            groups: a.group_ids.iter().filter_map(|g| name_of(*g)).collect(),
            cookie: cookie.expose().to_owned().into(),
            allow_disconnect: Some(a.allow_disconnect),
            rejoin_same_server: Some(a.rejoin_same_server),
            launch_args: a.launch_args,
            discord_muted: a.discord_muted,
            fps_cap: a.fps_cap,
            full_quality: a.full_quality,
            main: a.main,
            custom_flags: Some(a.custom_flags),
            profile: Some(a.profile.unwrap_or_default()),
        });
    }
    let (favourites, _) = backup_favourites(s, &groups, &user_of, false)?;
    Ok(BackupPayload {
        version: 1,
        exported_at: now_ms(),
        accounts,
        groups: backup_groups(&groups),
        favourites,
        settings: Some(without_local(
            serde_json::to_value(s.db.settings()?).map_err(|e| AppError::Internal(e.to_string()))?,
        )),
        discord_webhook: crate::discord::stored_url(s),
        game_rules: s.db.game_rules()?.into_values().collect(),
        remote_plus_key: plus::stored_key(&s.db)?.map(|key| key.text().to_owned().into()),
        timetable: timetable::to_backup(&s.db, &user_of)?,
    })
}

fn without_local(mut settings: serde_json::Value) -> serde_json::Value {
    if let Some(o) = settings.as_object_mut() {
        o.remove("remote");
        o.remove("autoBackup");
        o.remove("bootstrapper");
        o.remove("clientCpu");
    }
    settings
}

fn backup_groups(groups: &[Group]) -> Vec<BackupGroup> {
    groups
        .iter()
        .map(|g| BackupGroup {
            name: g.name.clone(),
            color: g.color.clone(),
            sort_order: g.sort_order,
            defaults: (g.defaults != GroupDefaults::default()).then(|| g.defaults.clone()),
        })
        .collect()
}

fn backup_favourites(
    s: &App,
    groups: &[Group],
    user_of: &std::collections::HashMap<i64, i64>,
    portable: bool,
) -> Result<(Vec<backup::BackupFavourite>, u32)> {
    let mut favourites = Vec::new();
    let mut left_out = 0;
    for row in s.db.favourites()? {
        let f = favourite_of(s, row)?;
        if portable && !shareable(&f.target) {
            left_out += 1;
            continue;
        }
        let options = crate::model::FavouriteOptions {
            same_server: f.options.same_server,
            fps_cap: f.options.fps_cap,
            profile: f.options.profile.clone(),
            ..Default::default()
        };
        let in_groups = groups.iter().filter(|g| f.options.group_ids.contains(&g.id)).map(|g| g.name.clone()).collect();
        favourites.push(backup::BackupFavourite {
            name: f.name,
            target: f.target,
            user_ids: f.account_ids.iter().filter_map(|id| user_of.get(id).copied()).collect(),
            in_tray: f.in_tray,
            options,
            groups: in_groups,
        });
    }
    Ok((favourites, left_out))
}

pub(super) fn shareable(t: &LaunchTarget) -> bool {
    matches!(
        t,
        LaunchTarget::Place { .. }
            | LaunchTarget::Server { .. }
            | LaunchTarget::Universe { .. }
            | LaunchTarget::FollowUser { .. }
            | LaunchTarget::Home
    )
}

const PC_ONLY_SETTINGS: [&str; 3] = ["launchMonitor", "onboarded", "advancedMode"];
const NOT_IN_SETTINGS_PATCH: [&str; 2] = ["multiInstance", "bandwidthKbps"];

pub(super) fn portable_settings(settings: serde_json::Value) -> serde_json::Value {
    let mut settings = without_local(settings);
    if let Some(o) = settings.as_object_mut() {
        for key in PC_ONLY_SETTINGS.iter().chain(&NOT_IN_SETTINGS_PATCH) {
            o.remove(*key);
        }
    }
    settings
}

pub(super) fn changed_keys(here: &serde_json::Value, file: &serde_json::Value) -> Vec<String> {
    let (here, file) = (portable_settings(here.clone()), portable_settings(file.clone()));
    let (Some(here), Some(file)) = (here.as_object(), file.as_object()) else { return Vec::new() };
    file.iter().filter(|(k, v)| here.get(*k).is_some_and(|h| h != *v)).map(|(k, _)| k.clone()).collect()
}

#[tauri::command(async)]
pub fn auto_backup_status(s: State<'_, App>) -> Result<AutoBackupStatus> {
    crate::autobackup::status(&s)
}

#[tauri::command]
pub async fn auto_backup_set(
    app: AppHandle,
    s: State<'_, App>,
    folder: String,
    every_days: u32,
    keep: u32,
    password: Option<String>,
    current_password: Option<String>,
) -> Result<AutoBackupStatus> {
    unlocked(&s)?;
    if every_days == 0 {
        crate::autobackup::configure(&s, AutoBackup::default(), None)?;
        return crate::autobackup::status(&s);
    }
    if every_days != 1 && every_days != 7 {
        return Err(AppError::Internal(format!("auto backup every {every_days} days")));
    }
    let password = password.unwrap_or_default();
    if password.chars().count() < MIN_BACKUP_PASSWORD {
        return Err(AppError::Invalid(tr!(
            "Use at least {min} characters for the backup password.",
            min = MIN_BACKUP_PASSWORD
        )));
    }
    crate::autobackup::check_folder(&folder)?;
    reauth(&app, &s, current_password, &export_prompt()).await?;
    crate::autobackup::configure(&s, AutoBackup { every_days, keep: keep.clamp(1, 30), folder }, Some(&password))?;
    throttle::record(&s.db, SecurityEventKind::AutoBackupSet, None, None);
    auto_backup_run(app).await
}

#[tauri::command]
pub async fn auto_backup_run(app: AppHandle) -> Result<AutoBackupStatus> {
    blocking(move || {
        let s = app.state::<App>();
        crate::autobackup::run(&s)?;
        crate::autobackup::status(&s)
    })
    .await?
}

#[tauri::command]
pub async fn auto_backup_test(app: AppHandle) -> Result<BackupCounts> {
    blocking(move || crate::autobackup::test(&app.state::<App>())).await?
}

fn check_backup(p: &backup::BackupPayload) -> Result<()> {
    let bad = |t: &str| t.chars().count() > 64;
    let wrong = p.version != 1
        || p.accounts.iter().any(|a| a.user_id <= 0 || bad(&a.username) || bad(&a.display_name))
        || p.game_rules.iter().any(|r| r.universe_id <= 0 || bad(&r.name))
        || !timetable::valid_backup(&p.timetable);
    let refused = || AppError::Invalid(tr!("This isn't a RoALT backup."));
    if wrong {
        return Err(refused());
    }
    check_shared(&p.groups, &p.favourites, refused)?;
    for a in &p.accounts {
        if let Some(args) = &a.launch_args {
            crate::launcher::launch_args(args)?;
        }
        if let Some(fps) = a.fps_cap {
            check_fps(fps)?;
        }
        if let Some(f) = &a.custom_flags {
            crate::launcher::flags::check(f)?;
        }
    }
    p.accounts.iter().try_for_each(|a| {
        crate::storage::check_meta(&AccountMeta {
            alias: a.alias.clone(),
            notes: a.notes.clone(),
            favourite: a.favourite,
        })
    })
}

fn check_shared(
    groups: &[BackupGroup],
    favourites: &[backup::BackupFavourite],
    refused: impl Fn() -> AppError,
) -> Result<()> {
    let bad = |t: &str| t.chars().count() > 64;
    if groups.iter().any(|g| bad(&g.name))
        || favourites
            .iter()
            .any(|f| f.name.is_empty() || bad(&f.name) || f.groups.len() > 200 || f.groups.iter().any(|g| bad(g)))
    {
        return Err(refused());
    }
    groups.iter().filter_map(|g| g.defaults.as_ref()).try_for_each(check_group_defaults)
}

fn import_groups(s: &App, groups: &[BackupGroup]) -> Result<()> {
    let here = s.db.groups()?;
    for g in groups {
        let id = s.db.group_by_name_or_create(&g.name, g.color.as_deref())?;
        if let Some(d) = &g.defaults
            && here.iter().find(|h| h.id == id).is_none_or(|h| h.defaults == GroupDefaults::default())
        {
            s.db.set_group_defaults(id, d)?;
        }
    }
    Ok(())
}

fn import_favourites(s: &App, favourites: &[backup::BackupFavourite]) -> Result<u32> {
    let have: Vec<String> = s.db.favourites()?.into_iter().map(|f| f.name).collect();
    let mut added = 0;
    for f in favourites.iter().filter(|f| !have.contains(&f.name)) {
        let ids: Vec<i64> = f.user_ids.iter().filter_map(|u| s.db.account_id_for_user(*u).ok().flatten()).collect();
        let json =
            zeroize::Zeroizing::new(serde_json::to_vec(&f.target).map_err(|e| AppError::Internal(e.to_string()))?);
        let blob = s.vault.encrypt(FAVOURITE_AAD, &json)?;
        let id = s.db.save_favourite(None, &f.name, &blob, &ids, f.in_tray)?;
        let o = crate::model::FavouriteOptions {
            same_server: f.options.same_server,
            fps_cap: f.options.fps_cap.filter(|&fps| check_fps(fps).is_ok()),
            group_ids: f.groups.iter().filter_map(|n| s.db.group_by_name_or_create(n, None).ok()).collect(),
            profile: f
                .options
                .profile
                .clone()
                .filter(|p| s.db.settings().is_ok_and(|v| crate::performance::check(p, &v).is_ok())),
            ..Default::default()
        };
        s.db.set_favourite_options(id, &o)?;
        added += 1;
    }
    Ok(added)
}

pub(super) const GLOBAL_KEYS: [&str; 8] = [
    "panicHotkey",
    "toggleHotkey",
    "tileHotkey",
    "tinyHotkey",
    "minimizeHotkey",
    "restoreHotkey",
    "nextClientHotkey",
    "prevClientHotkey",
];

fn restore_settings(app: &AppHandle, s: &App, payload: &BackupPayload) -> bool {
    let Some(mut json) = payload.settings.clone().map(without_local) else { return false };
    let apply = |json: serde_json::Value| {
        serde_json::from_value::<SettingsPatch>(json)
            .map_err(|e| AppError::Internal(e.to_string()))
            .and_then(|p| set_settings_on_main(app, p))
    };
    let done = apply(json.clone()).or_else(|e| {
        log::info!("backup settings refused ({e}); trying without its global keys");
        if let Some(o) = json.as_object_mut() {
            for key in GLOBAL_KEYS {
                o.remove(key);
            }
        }
        apply(json)
    });
    if let Err(e) = &done {
        log::warn!("backup settings not restored: {e}");
    }
    if let Some(url) = &payload.discord_webhook
        && let Err(e) = crate::discord::set(s, Some(url.as_str()))
    {
        log::warn!("backup webhook not restored: {e}");
    }
    done.is_ok()
}

#[tauri::command]
pub async fn backup_import(
    app: AppHandle,
    s: State<'_, App>,
    path: String,
    password: String,
    on_conflict: ConflictPolicy,
    settings: bool,
) -> Result<ImportReport> {
    unlocked(&s)?;
    let payload = blocking(move || backup::read(Path::new(&path), &password)).await??;
    check_backup(&payload)?;
    import_groups(&s, &payload.groups)?;
    let mut report = ImportReport::default();
    for a in &payload.accounts {
        let existing = s.db.account_id_for_user(a.user_id)?;
        if existing.is_some() && on_conflict == ConflictPolicy::Skip {
            report.skipped += 1;
            continue;
        }
        let Ok(mut cookie) = normalize_cookie(&a.cookie) else {
            report.failed += 1;
            continue;
        };
        if existing.is_some() {
            match s.api.authenticated_user(0, &cookie).await {
                Ok((u, rotated)) if u.id == a.user_id => cookie = rotated.unwrap_or(cookie),
                _ => {
                    report.failed += 1;
                    continue;
                }
            }
            tokio::time::sleep(Duration::from_millis(400)).await;
        }
        let blob = s.vault.encrypt(&cookie_aad(a.user_id), cookie.expose().as_bytes())?;
        let id = s.db.upsert_account(&NewAccount {
            user_id: a.user_id,
            username: &a.username,
            display_name: &a.display_name,
            cookie: &blob,
            status: AccountStatus::Unknown,
            checked_at: None,
        })?;
        s.db.set_meta(id, &AccountMeta { alias: a.alias.clone(), notes: a.notes.clone(), favourite: a.favourite })?;
        let gids = a.groups.iter().map(|n| s.db.group_by_name_or_create(n, None)).collect::<Result<Vec<_>>>()?;
        s.db.set_account_groups(id, &gids)?;
        if a.allow_disconnect.is_some() {
            s.db.update_account(
                id,
                &AccountPatch {
                    allow_disconnect: a.allow_disconnect,
                    rejoin_same_server: a.rejoin_same_server,
                    launch_args: Some(a.launch_args.clone().unwrap_or_default()),
                    discord_muted: Some(a.discord_muted),
                    fps_cap: Some(a.fps_cap.unwrap_or(0)),
                    full_quality: Some(a.full_quality),
                    custom_flags: a.custom_flags.clone(),
                    profile: a
                        .profile
                        .clone()
                        .filter(|p| s.db.settings().is_ok_and(|v| crate::performance::check(p, &v).is_ok()))
                        .map(crate::performance::per_client),
                    ..Default::default()
                },
            )?;
        }
        if a.main {
            s.db.update_account(id, &AccountPatch { main: Some(true), ..Default::default() })?;
        }
        if existing.is_some() { report.updated += 1 } else { report.added += 1 }
    }
    import_favourites(&s, &payload.favourites)?;
    let (rules, v) = (s.db.game_rules()?, s.db.settings()?);
    for r in payload
        .game_rules
        .iter()
        .filter(|r| !rules.contains_key(&r.universe_id) && crate::performance::check(&r.profile, &v).is_ok())
    {
        s.db.set_game_rule(r.universe_id, &r.name, &crate::performance::per_client(r.profile.clone()))?;
    }
    timetable::restore(&s.db, &payload.timetable, LocalTime::now())?;
    if let Some(key) = &payload.remote_plus_key {
        plus::restore_key(&app, key)?;
    }
    if settings && payload.settings.is_some() {
        report.settings = Some(restore_settings(&app, &s, &payload));
    }
    throttle::record(
        &s.db,
        SecurityEventKind::BackupImported,
        None,
        Some(&(report.added + report.updated).to_string()),
    );
    crate::tray::refresh(&app);
    accounts_changed(&app);
    Ok(report)
}

#[tauri::command(async)]
pub fn config_export(s: State<'_, App>, path: String) -> Result<ConfigCounts> {
    unlocked(&s)?;
    let groups = s.db.groups()?;
    let user_of = s.db.accounts()?.into_iter().map(|a| (a.id, a.user_id)).collect();
    let (favourites, left_out) = backup_favourites(&s, &groups, &user_of, true)?;
    let file = backup::ConfigFile {
        format: backup::CONFIG_FORMAT.into(),
        version: 1,
        exported_at: now_ms(),
        groups: backup_groups(&groups),
        favourites,
        settings: portable_settings(
            serde_json::to_value(s.db.settings()?).map_err(|e| AppError::Internal(e.to_string()))?,
        ),
    };
    let counts = ConfigCounts { groups: file.groups.len() as u32, favourites: file.favourites.len() as u32, left_out };
    backup::write_atomic(
        Path::new(&path),
        &serde_json::to_vec_pretty(&file).map_err(|e| AppError::Internal(e.to_string()))?,
    )?;
    Ok(counts)
}

fn read_config(path: &str) -> Result<backup::ConfigFile> {
    let refused = || AppError::Invalid(tr!("This isn't a RoALT settings file."));
    if std::fs::metadata(path)?.len() > backup::MAX_CONFIG_BYTES {
        return Err(refused());
    }
    let file = backup::parse_config(&std::fs::read(path)?)?;
    check_shared(&file.groups, &file.favourites, refused)?;
    Ok(file)
}

#[tauri::command(async)]
pub fn config_preview(s: State<'_, App>, path: String) -> Result<ConfigDiff> {
    let file = read_config(&path)?;
    let groups = s.db.groups()?;
    let favourites: Vec<String> = s.db.favourites()?.into_iter().map(|f| f.name).collect();
    let (skipped, new): (Vec<String>, Vec<String>) =
        file.favourites.into_iter().map(|f| f.name).partition(|n| favourites.contains(n));
    let here = serde_json::to_value(s.db.settings()?).map_err(|e| AppError::Internal(e.to_string()))?;
    Ok(ConfigDiff {
        new_groups: file
            .groups
            .into_iter()
            .map(|g| g.name)
            .filter(|n| !groups.iter().any(|h| h.name.to_lowercase() == n.trim().to_lowercase()))
            .collect(),
        new_favourites: new,
        skipped_favourites: skipped,
        settings_changed: changed_keys(&here, &file.settings),
    })
}

#[tauri::command]
pub async fn config_import(app: AppHandle, s: State<'_, App>, path: String, settings: bool) -> Result<ImportReport> {
    unlocked(&s)?;
    let file = read_config(&path)?;
    import_groups(&s, &file.groups)?;
    let added = import_favourites(&s, &file.favourites)?;
    let mut report = ImportReport { added, skipped: file.favourites.len() as u32 - added, ..Default::default() };
    if settings {
        let payload = BackupPayload {
            version: 1,
            exported_at: file.exported_at,
            accounts: Vec::new(),
            groups: Vec::new(),
            favourites: Vec::new(),
            settings: Some(portable_settings(file.settings)),
            discord_webhook: None,
            game_rules: Vec::new(),
            remote_plus_key: None,
            timetable: Vec::new(),
        };
        report.settings = Some(restore_settings(&app, &s, &payload));
    }
    crate::tray::refresh(&app);
    accounts_changed(&app);
    Ok(report)
}
