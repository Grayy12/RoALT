use super::history::MAX_SERVERS;
use super::remote::parse_remote_role;
use super::snapshots::stale_snapshots;
use super::*;
use crate::commands::now_ms;
use crate::model::{
    AccountPatch, AccountStatus, ActivityKind, CrashKind, GroupDefaults, GroupInput, RemoteRole, SecurityEventKind,
    ServerVisit, Standing, VaultMode,
};
use crate::vault::{Kdf, RecoveryRecord, VaultRecord};

#[test]
fn remote_roles_fail_closed_and_paired_ids_are_never_overwritten() {
    assert_eq!(parse_remote_role("control"), RemoteRole::Control);
    for raw in ["readonly", "Control", "viewer", ""] {
        assert_eq!(parse_remote_role(raw), RemoteRole::Readonly);
    }
    let db = Db::open_in_memory().unwrap();
    let row = |token: &str, role| RemoteDeviceRow {
        id: "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee".into(),
        label: "Phone".into(),
        pubkey: vec![4; 65],
        room_token: token.into(),
        role,
        scope: Scope::All,
        created_at: 1,
        last_seen_at: None,
    };
    db.remote_device_insert(&row("first", RemoteRole::Readonly), i64::MAX, &[]).unwrap();
    assert!(db.remote_device_insert(&row("second", RemoteRole::Control), i64::MAX, &[]).is_err());
    let kept = db.remote_device("aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee").unwrap().unwrap();
    assert_eq!((kept.room_token.as_str(), kept.role), ("first", RemoteRole::Readonly));
    db.conn()
        .execute(
            "INSERT INTO remote_devices (id, label, pubkey, room_token, created_at) VALUES ('x', 'l', x'04', 't', 1)",
            [],
        )
        .unwrap();
    let bare = db.remote_device("x").unwrap().unwrap();
    assert_eq!((bare.role, bare.scope), (RemoteRole::Readonly, Scope::All));
}

#[test]
fn a_device_limit_follows_group_members_and_outlives_its_groups() {
    use crate::remote::scope::Reach;
    let db = Db::open_in_memory().unwrap();
    let (a, b) = (add(&db, 1), add(&db, 2));
    let group = |name: &str| {
        db.save_group(&GroupInput { id: None, name: name.into(), color: None, defaults: None }).unwrap().id
    };
    let (farm, main) = (group("Farm"), group("Main"));
    db.set_account_groups(a, &[farm]).unwrap();
    db.set_account_groups(b, &[main]).unwrap();
    let scope = Scope::of(Some(vec![farm]));
    let row = RemoteDeviceRow {
        id: "d".into(),
        label: "Phone".into(),
        pubkey: vec![4; 65],
        room_token: "t".into(),
        role: RemoteRole::Control,
        scope: scope.clone(),
        created_at: 1,
        last_seen_at: None,
    };
    db.remote_device_insert(&row, i64::MAX, &[]).unwrap();
    let reach = || db.remote_device("d").unwrap().unwrap().scope.resolve(&db);
    assert!(reach().account(a) && !reach().account(b) && reach().group(farm) && !reach().group(main));
    db.set_account_groups(a, &[main]).unwrap();
    assert!(!reach().account(a), "moved out of the group");
    assert!(db.remote_device_set_scope("d", &Scope::of(Some(vec![farm, main]))).unwrap());
    assert!(reach().accounts(&[a, b]));
    db.remove_group(main).unwrap();
    let reused = group("Private");
    db.set_account_groups(b, &[reused]).unwrap();
    assert!(!reach().account(b), "a new group with the removed one's id isn't shared");
    db.remove_group(farm).unwrap();
    assert_eq!(reach(), Reach::Some { accounts: Default::default(), groups: Default::default() });
    assert!(db.remote_device_set_scope("d", &Scope::All).unwrap());
    assert_eq!(reach(), Reach::All);
}

#[test]
fn a_pending_remote_device_expires_unless_its_first_session_confirms_it() {
    let db = Db::open_in_memory().unwrap();
    let row = |id: &str| RemoteDeviceRow {
        id: id.into(),
        label: "Phone".into(),
        pubkey: vec![4; 65],
        room_token: format!("token-{id}"),
        role: RemoteRole::Readonly,
        scope: Scope::All,
        created_at: 1,
        last_seen_at: None,
    };
    db.remote_device_insert(&row("old"), i64::MAX, &[]).unwrap();
    assert_eq!(db.remote_device_touch_seen("old", 2).unwrap(), Some(FirstSession { replaced: vec![] }));
    db.remote_device_insert(&row("stale"), 100, &[]).unwrap();
    db.remote_device_insert(&row("held"), 200, &[]).unwrap();
    db.remote_device_insert(&row("new"), i64::MAX, &["old".into()]).unwrap();
    assert_eq!(db.remote_pending_ids().unwrap().len(), 3);
    assert_eq!(db.remote_devices_spend_pending(60).unwrap(), Vec::<String>::new());
    assert_eq!(db.remote_devices_spend_pending(40).unwrap(), ["Phone"], "the time spent adds up");
    assert!(db.remote_device("stale").unwrap().is_none());
    let ids = |db: &Db| {
        let mut ids = db.remote_devices().unwrap().into_iter().map(|d| d.id).collect::<Vec<_>>();
        ids.sort();
        ids
    };
    assert_eq!(ids(&db), ["held", "new", "old"], "the replaced row stays until its replacement is confirmed");
    assert_eq!(db.remote_device_touch_seen("new", 3).unwrap(), Some(FirstSession { replaced: vec!["old".into()] }));
    assert_eq!(ids(&db), ["held", "new"]);
    assert_eq!(db.remote_device_touch_seen("new", 4).unwrap(), None);
    assert_eq!(db.remote_device("new").unwrap().unwrap().last_seen_at, Some(4));
}

#[test]
fn a_device_push_subscription_is_set_cleared_and_goes_with_the_device() {
    let db = Db::open_in_memory().unwrap();
    let row = RemoteDeviceRow {
        id: "d".into(),
        label: "Phone".into(),
        pubkey: vec![4; 65],
        room_token: "t".into(),
        role: RemoteRole::Readonly,
        scope: Scope::All,
        created_at: 1,
        last_seen_at: None,
    };
    db.remote_device_insert(&row, i64::MAX, &[]).unwrap();
    assert!(db.remote_device_pushes().unwrap().is_empty());
    assert!(db.remote_device_set_push("d", Some("{}")).unwrap());
    assert_eq!(db.remote_device_pushes().unwrap(), [("d".to_owned(), "{}".to_owned(), Scope::All)]);
    db.remote_device_set_push("d", None).unwrap();
    assert!(db.remote_device_pushes().unwrap().is_empty());
    db.remote_device_set_push("d", Some("{}")).unwrap();
    db.remote_device_remove("d").unwrap();
    assert!(db.remote_device_pushes().unwrap().is_empty());
    assert!(!db.remote_device_set_push("gone", Some("{}")).unwrap());
}

#[test]
fn a_re_pairing_that_proved_two_old_devices_drops_both_on_its_first_session() {
    let db = Db::open_in_memory().unwrap();
    let row = |id: &str| RemoteDeviceRow {
        id: id.into(),
        label: "Phone".into(),
        pubkey: vec![4; 65],
        room_token: format!("token-{id}"),
        role: RemoteRole::Readonly,
        scope: Scope::All,
        created_at: 1,
        last_seen_at: None,
    };
    for id in ["a", "b", "other"] {
        db.remote_device_insert(&row(id), i64::MAX, &[]).unwrap();
        db.remote_device_touch_seen(id, 2).unwrap();
    }
    db.remote_device_insert(&row("c"), i64::MAX, &["a".into(), "b".into(), "gone".into()]).unwrap();
    assert_eq!(
        db.remote_device_touch_seen("c", 3).unwrap(),
        Some(FirstSession { replaced: vec!["a".into(), "b".into()] })
    );
    let mut ids = db.remote_devices().unwrap().into_iter().map(|d| d.id).collect::<Vec<_>>();
    ids.sort();
    assert_eq!(ids, ["c", "other"]);
}

#[test]
fn one_bad_setting_keeps_the_others() {
    let v = readable_settings(r#"{"autoLockMinutes":7,"theme":"neon","launchDelayMs":9000}"#).unwrap();
    assert_eq!((v.auto_lock_minutes, v.launch_delay_ms), (7, 9000));
    assert_eq!(v.theme, Settings::default().theme);
}

#[test]
fn a_removed_accounts_id_is_never_used_again() {
    let db = Db::open_in_memory().unwrap();
    let add = |user: i64| {
        db.upsert_account(&NewAccount {
            user_id: user,
            username: "u",
            display_name: "d",
            cookie: b"x",
            status: AccountStatus::Unknown,
            checked_at: None,
        })
        .unwrap()
    };
    let (a, b) = (add(1), add(2));
    let f = db.save_favourite(None, "f", b"t", &[a, b], false).unwrap();
    db.remove_accounts(&[b]).unwrap();
    assert_eq!(db.favourites().unwrap().iter().find(|x| x.id == f).unwrap().account_ids, [a]);
    let c = add(3);
    assert!(c > b, "{c} after {b}");
    assert_eq!(add(3), c);
}

pub(crate) fn add(db: &Db, user_id: i64) -> i64 {
    let name = format!("user{user_id}");
    db.upsert_account(&NewAccount {
        user_id,
        username: &name,
        display_name: &name,
        cookie: b"blob",
        status: AccountStatus::Unknown,
        checked_at: None,
    })
    .unwrap()
}

fn group(db: &Db, name: &str) -> i64 {
    db.save_group(&GroupInput { id: None, name: name.into(), color: None, defaults: None }).unwrap().id
}

fn order(db: &Db) -> Vec<i64> {
    db.accounts().unwrap().iter().map(|a| a.id).collect()
}

fn patch(f: fn(&mut AccountPatch)) -> AccountPatch {
    let mut p = AccountPatch::default();
    f(&mut p);
    p
}

fn is_invalid<T>(r: Result<T>) -> bool {
    matches!(r, Err(AppError::Invalid(_)))
}

#[test]
fn opens_migrated_in_memory() {
    let db = Db::open_in_memory().unwrap();
    assert!(db.accounts().unwrap().is_empty());
    assert!(db.groups().unwrap().is_empty());
    assert!(db.vault_record().unwrap().is_none());
}

#[test]
fn a_newer_versions_data_is_named_not_a_storage_error() {
    let conn = Connection::open_in_memory().unwrap();
    conn.pragma_update(None, "user_version", 99).unwrap();
    match Db::init(conn, None) {
        Err(AppError::Invalid(m)) => assert!(m.contains("newer RoALT"), "{m}"),
        other => panic!("expected the newer-data message, got {:?}", other.map(drop)),
    }
}

#[test]
fn opens_file_in_wal_and_reopens() {
    let dir = std::env::temp_dir().join(format!("roalt-test-{}", uuid::Uuid::new_v4()));
    let path = dir.join("nested").join("roalt.db");
    {
        let db = Db::open(&path).unwrap();
        add(&db, 1);
        let mode: String = db.conn().query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
        assert_eq!(mode, "wal");
    }
    assert_eq!(Db::open(&path).unwrap().accounts().unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn copies_itself_while_open() {
    let dir = std::env::temp_dir().join(format!("roalt-test-{}", uuid::Uuid::new_v4()));
    let db = Db::open(&dir.join("roalt.db")).unwrap();
    add(&db, 1);
    add(&db, 2);
    let copy = dir.join("moved").join("roalt.db");
    std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
    db.copy_to(&copy, || Ok(())).unwrap();
    add(&db, 3);
    let users = |db: &Db| db.accounts().unwrap().iter().map(|a| a.user_id).collect::<Vec<_>>();
    assert_eq!(users(&Db::open(&copy).unwrap()), [1, 2]);
    assert_eq!(users(&db), [1, 2, 3]);
    assert!(db.copy_to(&copy, || Ok(())).is_err());
    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn replaced_key_wrap_leaves_no_trace_on_disk() {
    let dir = std::env::temp_dir().join(format!("roalt-test-{}", uuid::Uuid::new_v4()));
    let path = dir.join("roalt.db");
    let old = b"OLD-DPAPI-WRAP-MARKER-0123456789".to_vec();
    let db = Db::open(&path).unwrap();
    db.save_vault_record(&VaultRecord { mode: VaultMode::Dpapi, wrapped_key: old.clone(), kdf: None }).unwrap();
    add(&db, 1);
    let master = VaultRecord {
        mode: VaultMode::Master,
        wrapped_key: vec![9; 64],
        kdf: Some(Kdf { salt: vec![7; 16], m_kib: 65536, t: 3, p: 4 }),
    };
    db.save_vault_record(&master).unwrap();
    for f in ["roalt.db", "roalt.db-wal"] {
        let bytes = std::fs::read(dir.join(f)).unwrap_or_default();
        assert!(!bytes.windows(old.len()).any(|w| w == old.as_slice()), "old wrap left in {f}");
    }
    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}

fn master_record(wrap: u8) -> VaultRecord {
    VaultRecord {
        mode: VaultMode::Master,
        wrapped_key: vec![wrap; 64],
        kdf: Some(Kdf { salt: vec![7; 16], m_kib: 65536, t: 3, p: 4 }),
    }
}

fn recovery_record(wrap: u8) -> RecoveryRecord {
    RecoveryRecord { wrapped_key: vec![wrap; 64], kdf: Kdf { salt: vec![8; 16], m_kib: 262144, t: 3, p: 4 } }
}

#[test]
fn recovery_record_outlives_a_password_change_but_not_master_mode() {
    let db = Db::open_in_memory().unwrap();
    assert_eq!(db.recovery_record().unwrap(), None);
    db.save_vault_record(&master_record(1)).unwrap();

    db.save_recovery_record(&recovery_record(2)).unwrap();
    assert_eq!(db.recovery_record().unwrap(), Some(recovery_record(2)));
    db.save_recovery_record(&recovery_record(3)).unwrap();
    assert_eq!(db.recovery_record().unwrap(), Some(recovery_record(3)), "one code at a time");

    db.save_vault_record(&master_record(4)).unwrap();
    assert_eq!(db.recovery_record().unwrap(), Some(recovery_record(3)), "a password change keeps it");

    db.save_vault_and_recovery(&master_record(5), &recovery_record(6)).unwrap();
    assert_eq!(db.vault_record().unwrap(), Some(master_record(5)));
    assert_eq!(db.recovery_record().unwrap(), Some(recovery_record(6)));

    db.save_vault_record(&VaultRecord { mode: VaultMode::Dpapi, wrapped_key: vec![9; 64], kdf: None }).unwrap();
    assert_eq!(db.recovery_record().unwrap(), None, "leaving master mode deletes it");
}

#[test]
fn saving_vault_and_recovery_is_all_or_nothing() {
    let db = Db::open_in_memory().unwrap();
    db.save_vault_record(&master_record(1)).unwrap();
    db.save_recovery_record(&recovery_record(2)).unwrap();
    db.conn()
        .execute_batch(
            "CREATE TRIGGER no_recovery BEFORE INSERT ON vault_recovery BEGIN SELECT RAISE(ABORT, 'no'); END;",
        )
        .unwrap();
    assert!(db.save_vault_and_recovery(&master_record(3), &recovery_record(4)).is_err());
    assert_eq!(db.vault_record().unwrap(), Some(master_record(1)), "the old password still opens it");
    assert_eq!(db.recovery_record().unwrap(), Some(recovery_record(2)), "and the old code");
}

#[test]
fn migration_keeps_an_existing_vault() {
    let mut conn = Connection::open_in_memory().unwrap();
    migrations().to_version(&mut conn, 8).unwrap();
    conn.execute(
            "INSERT INTO vault (id, mode, wrapped_key, kdf_salt, kdf_m_kib, kdf_t, kdf_p) VALUES (1, 'master', ?1, ?2, 65536, 3, 4)",
            params![vec![1u8; 64], vec![7u8; 16]],
        )
        .unwrap();
    let db = Db::init(conn, None).unwrap();
    assert_eq!(db.vault_record().unwrap(), Some(master_record(1)));
    assert_eq!(db.recovery_record().unwrap(), None);
}

#[test]
fn a_behind_database_is_snapshotted_before_migrating() {
    let dir = std::env::temp_dir().join(format!("roalt-test-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("roalt.db");
    let mut plain = Connection::open(&path).unwrap();
    migrations().to_version(&mut plain, 8).unwrap();
    plain
            .execute(
                "INSERT INTO accounts (user_id, username, display_name, sort_order, cookie, status, created_at, updated_at) VALUES (42, 'n', 'n', 0, x'00', 'valid', 0, 0)",
                [],
            )
            .unwrap();
    drop(plain);
    drop(Db::open(&path).unwrap());
    let snaps = snapshot_dir(&path);
    let names = || {
        let mut n: Vec<String> =
            std::fs::read_dir(&snaps).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        n.sort();
        n
    };
    let found = names();
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found[0].starts_with("roalt-v8-") && found[0].ends_with(".db") && found[1] == format!("{}.key", found[0]));
    let snap = snaps.join(&found[0]);
    let c = Connection::open(&snap).unwrap();
    cipher::unlock(&c, &cipher::read_key(&snap).unwrap()).unwrap();
    assert_eq!(c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).unwrap(), 8);
    assert_eq!(c.query_row("SELECT user_id FROM accounts", [], |r| r.get::<_, i64>(0)).unwrap(), 42);
    drop(c);
    drop(Db::open(&path).unwrap());
    assert_eq!(names(), found);
    drop_snapshots(&path);
    assert!(!snaps.exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stale_snapshots_keeps_newest_three() {
    let names: Vec<String> = [
        "roalt-v23-20261201-090000.db",
        "roalt-v23-20261201-090000.db.key",
        "roalt-v9-20261203-120000.db",
        "roalt-v22-20261130-235959.db",
        "roalt-v8-20261202-000000.db",
        "notes.txt",
        "roalt-v23-20261204-080000.db.partial",
    ]
    .map(String::from)
    .to_vec();
    assert_eq!(stale_snapshots(&names, 3), ["roalt-v22-20261130-235959.db"]);
    assert!(stale_snapshots(&names[..3], 3).is_empty());
}

#[test]
fn pruning_never_takes_the_qa_snapshots() {
    let names: Vec<String> = [
        "roalt-preqa-v20-20200101-000000.db",
        "roalt-qa-left-20200101-000000.db",
        "roalt-v1-20261201-090000.db",
        "roalt-v2-20261202-090000.db",
        "roalt-v3-20261203-090000.db",
    ]
    .map(String::from)
    .to_vec();
    assert_eq!(stale_snapshots(&names, 1), ["roalt-v1-20261201-090000.db", "roalt-v2-20261202-090000.db"]);
}

#[test]
fn key_rotation_writes_the_values_it_is_given() {
    let db = Db::open_in_memory().unwrap();
    db.set_setting_value("kept", Some("old")).unwrap();
    db.commit_key_rotation(&master_record(2), &[], &[], &[], &[("discord_webhook", Some("aa".into())), ("kept", None)])
        .unwrap();
    assert_eq!(db.setting_value("discord_webhook").unwrap().as_deref(), Some("aa"));
    assert_eq!(db.setting_value("kept").unwrap().as_deref(), Some("old"));
    assert_eq!(db.vault_record().unwrap(), Some(master_record(2)));
}

#[test]
fn replaced_recovery_wrap_leaves_no_trace_on_disk() {
    let dir = std::env::temp_dir().join(format!("roalt-test-{}", uuid::Uuid::new_v4()));
    let path = dir.join("roalt.db");
    let db = Db::open(&path).unwrap();
    db.save_vault_record(&master_record(1)).unwrap();
    let old = b"OLD-RECOVERY-WRAP-MARKER-0123456".to_vec();
    db.save_recovery_record(&RecoveryRecord { wrapped_key: old.clone(), ..recovery_record(2) }).unwrap();
    add(&db, 1);
    db.save_recovery_record(&recovery_record(3)).unwrap();
    for f in ["roalt.db", "roalt.db-wal"] {
        let bytes = std::fs::read(dir.join(f)).unwrap_or_default();
        assert!(!bytes.windows(old.len()).any(|w| w == old.as_slice()), "old wrap left in {f}");
    }
    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn one_main_account_listed_first() {
    let db = Db::open_in_memory().unwrap();
    let (a, b) = (add(&db, 1), add(&db, 2));
    let main = |v| AccountPatch { main: Some(v), ..Default::default() };
    let mains = |db: &Db| db.accounts().unwrap().iter().filter(|x| x.main).map(|x| x.id).collect::<Vec<_>>();
    db.update_account(a, &main(true)).unwrap();
    db.update_account(b, &main(true)).unwrap();
    assert_eq!(mains(&db), [b]);
    assert_eq!(db.accounts().unwrap()[0].id, b, "the MAIN is listed first");
    db.update_account(b, &main(false)).unwrap();
    assert!(mains(&db).is_empty());
}

#[test]
fn set_cookie_keeps_the_rest_of_the_row() {
    let db = Db::open_in_memory().unwrap();
    let id = add(&db, 1);
    let g = group(&db, "Alts");
    let p =
        AccountPatch { alias: Some("farm".into()), group_ids: Some(vec![g]), main: Some(true), ..Default::default() };
    db.update_account(id, &p).unwrap();
    let before = db.account(id).unwrap();
    db.set_cookie(id, b"fresh").unwrap();
    let a = db.account(id).unwrap();
    assert_eq!(db.account_cookie(id).unwrap(), (1, b"fresh".to_vec()));
    assert_eq!((a.alias.as_str(), a.group_ids.clone(), a.main), ("farm", vec![g], true));
    assert_eq!(a.profile, before.profile);
}

#[test]
fn upsert_updates_and_keeps_user_details() {
    let db = Db::open_in_memory().unwrap();
    let other = add(&db, 1);
    let id = add(&db, 2);
    let (g1, g2) = (group(&db, "Alts"), group(&db, "Main"));
    let p = AccountPatch {
        alias: Some(" farm ".into()),
        notes: Some("n".into()),
        favourite: Some(true),
        group_ids: Some(vec![g2, g1]),
        allow_disconnect: Some(true),
        rejoin_same_server: Some(true),
        launch_args: Some(" --fast ".into()),
        discord_muted: Some(true),
        fps_cap: None,
        full_quality: None,
        main: None,
        custom_flags: None,
        clear_client_limits: None,
        profile: None,
    };

    db.update_account(id, &p).unwrap();
    db.reorder_accounts(&[id, other]).unwrap();
    let prefs = crate::model::ClientPrefs {
        limits: crate::model::Limits { cpu_cap: Some(25), eco: true, ..Default::default() },
        anti_afk: false,
    };
    db.set_client_limits(id, Some(&prefs)).unwrap();
    assert_eq!(db.account(other).unwrap().client_limits, None);
    db.set_client_limits(other, Some(&Default::default())).unwrap();
    assert_eq!(db.account(other).unwrap().client_limits, Some(Default::default()));
    db.set_client_limits(other, None).unwrap();
    assert_eq!(db.account(other).unwrap().client_limits, None);

    let new = NewAccount {
        user_id: 2,
        username: "renamed",
        display_name: "Shown",
        cookie: b"new",
        status: AccountStatus::Valid,
        checked_at: Some(5),
    };
    assert_eq!(db.upsert_account(&new).unwrap(), id);
    let a = db.account(id).unwrap();
    assert_eq!((a.username.as_str(), a.display_name.as_str()), ("renamed", "Shown"));
    assert_eq!((a.status, a.status_checked_at), (AccountStatus::Valid, Some(5)));
    assert_eq!((a.alias.as_str(), a.notes.as_str()), ("farm", "n"));
    assert!(a.favourite && a.allow_disconnect && a.discord_muted && a.rejoin_same_server);
    assert_eq!(a.launch_args.as_deref(), Some("--fast"));
    assert_eq!(a.group_ids, vec![g1, g2]);
    assert_eq!(a.sort_order, 0);
    assert_eq!(db.account_cookie(id).unwrap(), (2, b"new".to_vec()));
    assert_eq!(db.account_id_for_user(2).unwrap(), Some(id));
    assert_eq!(db.account_id_for_user(99).unwrap(), None);
    assert_eq!(db.accounts().unwrap().len(), 2);
    assert_eq!(a.client_limits, Some(prefs));
    db.update_account(id, &AccountPatch { clear_client_limits: Some(true), ..Default::default() }).unwrap();
    assert_eq!(db.account(id).unwrap().client_limits, None);
}

#[test]
fn new_accounts_go_last() {
    let db = Db::open_in_memory().unwrap();
    let (a, b) = (add(&db, 1), add(&db, 2));
    db.reorder_accounts(&[b, a]).unwrap();
    let c = add(&db, 3);
    assert_eq!(order(&db), vec![b, a, c]);
    assert_eq!(db.account(c).unwrap().sort_order, 2);
}

#[test]
fn reorder_with_partial_list() {
    let db = Db::open_in_memory().unwrap();
    let ids: Vec<i64> = (1..=4).map(|u| add(&db, u)).collect();
    db.reorder_accounts(&[ids[2], 999, ids[0], ids[2]]).unwrap();
    assert_eq!(order(&db), vec![ids[2], ids[0], ids[1], ids[3]]);
    let sorts: Vec<i64> = db.accounts().unwrap().iter().map(|a| a.sort_order).collect();
    assert_eq!(sorts, vec![0, 1, 2, 3]);
}

#[test]
fn prune_keeps_what_is_still_read() {
    let db = Db::open_in_memory().unwrap();
    let own = db.account(add(&db, 1)).unwrap().user_id;
    const DAY: i64 = 24 * 3_600_000;
    let now = 100 * DAY;
    let rows = [
        ("player:5", now - 2 * DAY, false),
        ("player:6", now - DAY / 2, true),
        ("gamestats:7", now - 2 * DAY, false),
        ("search:blox", now - 2 * DAY, false),
        ("search:bee", now - DAY / 2, true),
        ("game:8", 0, true),
        ("rolimons", 0, true),
        ("value:999", now - 31 * DAY, false),
        ("value:998", now - 2 * DAY, true),
    ];
    for (k, at, _) in rows {
        db.cache_put(k, "{}", at).unwrap();
    }
    db.cache_put(&format!("value:{own}"), "{}", 0).unwrap();
    db.cache_put(&format!("info:{own}"), "{}", 0).unwrap();
    assert_eq!(db.prune_cache(now).unwrap(), 4);
    for (k, _, kept) in rows {
        assert_eq!(db.cache_get(k, i64::MAX / 2, now).unwrap().is_some(), kept, "{k}");
    }
    assert!(db.cache_get(&format!("value:{own}"), i64::MAX / 2, now).unwrap().is_some(), "an account's own count");
    assert!(db.cache_get(&format!("info:{own}"), i64::MAX / 2, now).unwrap().is_some());
}

#[test]
fn migration_moves_the_background_to_raw_bytes() {
    let mut conn = Connection::open_in_memory().unwrap();
    migrations().to_version(&mut conn, 25).unwrap();
    conn.execute("INSERT INTO settings (key, value) VALUES ('background', '89504e47ff')", []).unwrap();
    let db = Db::init(conn, None).unwrap();
    assert_eq!(db.blob("background").unwrap(), Some(vec![0x89, b'P', b'N', b'G', 0xff]));
    assert_eq!(db.setting_value("background").unwrap(), None);
    db.set_blob("background", None).unwrap();
    assert_eq!(db.blob("background").unwrap(), None);
}

#[test]
fn accounts_cached_reads_each_accounts_row() {
    let db = Db::open_in_memory().unwrap();
    let (a, b) = (add(&db, 1), add(&db, 2));
    db.cache_put("value:1", "one", 5).unwrap();
    db.cache_put("value:3", "stranger", 5).unwrap();
    assert_eq!(db.accounts_cached("value:", None).unwrap(), vec![(a, 1, Some(("one".to_owned(), 5))), (b, 2, None)]);
    assert_eq!(db.accounts_cached("value:", Some([b].as_slice())).unwrap(), vec![(b, 2, None)]);
    assert_eq!(db.account_count().unwrap(), 2);
    assert_eq!(db.account_ids().unwrap(), db.accounts().unwrap().iter().map(|x| x.id).collect::<Vec<_>>());
}

#[test]
fn remove_cascades_groups() {
    let db = Db::open_in_memory().unwrap();
    let (a, b) = (add(&db, 1), add(&db, 2));
    let g = group(&db, "G");
    db.set_account_groups(a, &[g]).unwrap();
    db.set_account_groups(b, &[g]).unwrap();
    let (ua, ub) = (db.account(a).unwrap().user_id, db.account(b).unwrap().user_id);
    for k in [format!("info:{ua}"), format!("headshot:{ua}"), format!("value:{ua}"), format!("info:{ub}")] {
        db.cache_put(&k, "{}", 1).unwrap();
    }
    db.remove_accounts(&[a, 404]).unwrap();
    for k in [format!("info:{ua}"), format!("headshot:{ua}"), format!("value:{ua}")] {
        assert_eq!(db.cache_get(&k, i64::MAX / 2, 1).unwrap(), None, "{k}");
    }
    assert!(db.cache_get(&format!("info:{ub}"), i64::MAX / 2, 1).unwrap().is_some());
    assert_eq!(order(&db), vec![b]);
    let links: i64 = db.conn().query_row("SELECT COUNT(*) FROM account_groups", [], |r| r.get(0)).unwrap();
    assert_eq!(links, 1);
    db.remove_group(g).unwrap();
    assert!(db.account(b).unwrap().group_ids.is_empty());
    assert!(matches!(db.account(a), Err(AppError::NotFound)));
}

#[test]
fn update_account_validates() {
    let db = Db::open_in_memory().unwrap();
    let id = add(&db, 1);
    assert!(is_invalid(db.update_account(id, &patch(|p| p.alias = Some("x".repeat(65))))));
    assert!(is_invalid(db.update_account(id, &patch(|p| p.notes = Some("x".repeat(2001))))));
    assert!(is_invalid(db.update_account(id, &patch(|p| p.group_ids = Some(vec![77])))));
    assert!(matches!(db.update_account(404, &AccountPatch::default()), Err(AppError::NotFound)));

    let mixed = AccountPatch { alias: Some("kept?".into()), group_ids: Some(vec![77]), ..Default::default() };
    assert!(is_invalid(db.update_account(id, &mixed)));
    assert_eq!(db.account(id).unwrap().alias, "");

    db.update_account(id, &patch(|p| p.alias = Some("é".repeat(64)))).unwrap();
    assert_eq!(db.account(id).unwrap().alias.chars().count(), 64);
}

#[test]
fn groups_unique_and_rename() {
    let db = Db::open_in_memory().unwrap();
    let input = |id: Option<i64>, name: &str, color: Option<&str>| GroupInput {
        id,
        name: name.into(),
        color: color.map(Into::into),
        defaults: None,
    };
    let g = db.save_group(&input(None, "  PvP ", Some("#ABCDEF"))).unwrap();
    assert_eq!((g.name.as_str(), g.color.as_deref(), g.sort_order), ("PvP", Some("#abcdef"), 0));
    assert!(is_invalid(db.save_group(&input(None, "pvp", None))));
    assert!(is_invalid(db.save_group(&input(None, "   ", None))));
    assert!(is_invalid(db.save_group(&input(None, &"x".repeat(41), None))));
    assert!(is_invalid(db.save_group(&input(None, "x", Some("#fff")))));

    let other = group(&db, "Farm");
    let renamed = db.save_group(&input(Some(g.id), "PVP", None)).unwrap();
    assert_eq!((renamed.id, renamed.name.as_str(), renamed.color), (g.id, "PVP", None));
    assert!(is_invalid(db.save_group(&input(Some(other), "pvp", None))));
    assert!(matches!(db.save_group(&input(Some(404), "New", None)), Err(AppError::NotFound)));
    let names: Vec<String> = db.groups().unwrap().into_iter().map(|g| g.name).collect();
    assert_eq!(names, vec!["PVP", "Farm"]);
}

#[test]
fn group_by_name_or_create_is_idempotent() {
    let db = Db::open_in_memory().unwrap();
    let a = db.group_by_name_or_create("Alts", Some("#123456")).unwrap();
    assert_eq!(db.group_by_name_or_create(" alts ", None).unwrap(), a);
    assert_eq!(db.groups().unwrap().len(), 1);
    assert_ne!(db.group_by_name_or_create("Mains", None).unwrap(), a);
}

#[test]
fn stored_settings_with_park_minimized_still_load() {
    let db = Db::open_in_memory().unwrap();
    db.save_settings(&Settings { auto_lock_minutes: 3, ..Settings::default() }).unwrap();
    db.conn()
        .execute("UPDATE settings SET value = json_set(value, '$.parkMinimized', 1) WHERE key = 'settings'", [])
        .unwrap();
    let raw: String =
        db.conn().query_row("SELECT value FROM settings WHERE key = 'settings'", [], |r| r.get(0)).unwrap();
    assert!(raw.contains("parkMinimized"));
    assert_eq!(db.settings().unwrap().auto_lock_minutes, 3);
}

#[test]
fn settings_default_and_round_trip() {
    let db = Db::open_in_memory().unwrap();
    assert_eq!(db.settings().unwrap(), Settings::default());
    let discord = crate::model::DiscordEvents { report_at: "07:00".into(), ..Default::default() };
    let s = Settings { auto_lock_minutes: 3, clipboard_clear_seconds: 9, discord, ..Settings::default() };
    db.save_settings(&s).unwrap();
    db.save_settings(&s).unwrap();
    assert_eq!(db.settings().unwrap(), s);
    db.conn().execute("UPDATE settings SET value = 'nope' WHERE key = 'settings'", []).unwrap();
    assert_eq!(db.settings().unwrap(), Settings::default());
    let old = r#"{"autoLockMinutes":3,"remote":{"enabled":true}}"#;
    db.conn().execute("UPDATE settings SET value = ?1 WHERE key = 'settings'", [old]).unwrap();
    assert_eq!(db.settings().unwrap().auto_lock_minutes, 3);

    let on = Settings { allow_public_networks: false, ..Settings::default() };
    let db2 = Db::open_in_memory().unwrap();
    db2.set_setting_value(PUBLIC_GUARD_OFF_ONCE, None).unwrap();
    db2.save_settings(&on).unwrap();
    db2.public_guard_off_once().unwrap();
    assert!(db2.settings().unwrap().allow_public_networks, "off once");
    db2.save_settings(&on).unwrap();
    db2.public_guard_off_once().unwrap();
    assert!(!db2.settings().unwrap().allow_public_networks, "the user's later choice stays");
    assert!(Settings::default().allow_public_networks);

    let heavy = Settings { background_dim: 90, ..Settings::default() };
    db2.set_setting_value(BACKGROUND_COVER_ONCE, None).unwrap();
    db2.save_settings(&heavy).unwrap();
    db2.background_cover_once().unwrap();
    assert_eq!(db2.settings().unwrap().background_dim, Settings::default().background_dim);
    db2.save_settings(&heavy).unwrap();
    db2.background_cover_once().unwrap();
    assert_eq!(db2.settings().unwrap().background_dim, 90, "the user's later choice stays");

    for (main_first, mode) in [(true, crate::model::TunerMode::Auto), (false, crate::model::TunerMode::Watch)] {
        let db3 = Db::open_in_memory().unwrap();
        db3.set_setting_value(TUNER_FROM_MAIN_FIRST_ONCE, None).unwrap();
        db3.set_setting_value("settings", Some(&format!(r#"{{"mainFirst":{main_first},"fairCap":true}}"#))).unwrap();
        db3.tuner_from_main_first_once().unwrap();
        assert_eq!((db3.settings().unwrap().tuner.mode, db3.settings().unwrap().fair_cap), (mode, true));
        db3.save_settings(&Settings {
            tuner: crate::model::TunerSettings { mode: crate::model::TunerMode::Off, ..Default::default() },
            ..Settings::default()
        })
        .unwrap();
        db3.tuner_from_main_first_once().unwrap();
        assert_eq!(db3.settings().unwrap().tuner.mode, crate::model::TunerMode::Off, "the user's later choice stays");
    }
    assert_eq!(Settings::default().tuner.mode, crate::model::TunerMode::Watch);

    for has_account in [true, false] {
        let db4 = Db::open_in_memory().unwrap();
        assert!(!db4.settings().unwrap().advanced_mode, "a new install starts simple");
        db4.save_settings(&Settings { fps_cap: 45, ..Settings::default() }).unwrap();
        if has_account {
            add(&db4, 7);
        }
        db4.advanced_for_existing_once().unwrap();
        assert!(!db4.settings().unwrap().advanced_mode, "accounts added after the first start change nothing");
        db4.set_setting_value(ADVANCED_FOR_EXISTING_ONCE, None).unwrap();
        db4.advanced_for_existing_once().unwrap();
        let v = db4.settings().unwrap();
        assert_eq!((v.advanced_mode, v.fps_cap), (has_account, 45));
        db4.save_settings(&Settings { advanced_mode: false, ..v }).unwrap();
        db4.advanced_for_existing_once().unwrap();
        assert!(!db4.settings().unwrap().advanced_mode, "the user's later choice stays");
    }

    assert_eq!(db.setting_value("discord_webhook").unwrap(), None);
    db.set_setting_value("discord_webhook", Some("00ff")).unwrap();
    db.save_settings(&s).unwrap();
    assert_eq!((db.setting_value("discord_webhook").unwrap().as_deref(), db.settings().unwrap()), (Some("00ff"), s));
    db.set_setting_value("discord_webhook", None).unwrap();
    assert_eq!(db.setting_value("discord_webhook").unwrap(), None);
}

#[test]
fn server_history_keeps_the_newest_per_account() {
    let db = Db::open_in_memory().unwrap();
    let id = add(&db, 1);
    let visit = |job: &str, at| ServerVisit { place_id: 7, job_id: job.into(), private: false, joined_at: at };
    db.add_server(id, &visit("a", 1)).unwrap();
    db.add_server(id, &visit("a", 2)).unwrap();
    assert_eq!(db.servers(id).unwrap().len(), 1, "the same server again isn't a new visit");
    assert_eq!(db.servers_since(7, 1).unwrap(), ["a"]);
    assert!(
        db.servers_since(7, 2).unwrap().is_empty() && db.servers_since(8, 0).unwrap().is_empty(),
        "older, or another game's"
    );
    for i in 0..MAX_SERVERS + 5 {
        db.add_server(id, &visit(&format!("job{i}"), i)).unwrap();
    }
    let all = db.servers(id).unwrap();
    assert_eq!(all.len() as i64, MAX_SERVERS);
    assert_eq!(all[0].job_id, format!("job{}", MAX_SERVERS + 4), "newest first");
    db.add_server(id + 1, &visit("late", 3)).expect("an account deleted while its client runs is no error");
    assert!(db.servers_since(7, 0).unwrap().iter().all(|job| job != "late"));
}

#[test]
fn recent_servers_lists_each_server_once_with_its_accounts() {
    let db = Db::open_in_memory().unwrap();
    let (a, b) = (add(&db, 1), add(&db, 2));
    let visit = |job: &str, private, at| ServerVisit { place_id: 7, job_id: job.into(), private, joined_at: at };
    db.add_server(a, &visit("old", false, 1)).unwrap();
    db.add_server(a, &visit("shared", false, 2)).unwrap();
    db.add_server(b, &visit("shared", false, 5)).unwrap();
    db.add_server(b, &visit("vip", true, 3)).unwrap();
    let got = db.recent_servers().unwrap();
    assert_eq!(
        got.iter().map(|s| s.job_id.as_str()).collect::<Vec<_>>(),
        ["shared", "vip", "old"],
        "newest visit first"
    );
    let mut ids = got[0].account_ids.clone();
    ids.sort_unstable();
    assert_eq!((ids, got[0].joined_at, got[1].private), (vec![a, b], 5, true));
}

#[test]
fn full_quality_is_kept() {
    let db = Db::open_in_memory().unwrap();
    let id = add(&db, 1);
    assert!(!db.account(id).unwrap().full_quality);
    db.update_account(id, &patch(|p| p.full_quality = Some(true))).unwrap();
    assert!(db.account(id).unwrap().full_quality);
    assert_eq!(db.full_quality_accounts().unwrap(), [id]);
}

#[test]
fn the_first_group_that_says_so_mutes_and_clearing_overrides_keeps_the_rest_of_a_profile() {
    use crate::performance::Profile;
    let db = Db::open_in_memory().unwrap();
    let group = |name: &str, mute_on_launch| {
        db.save_group(&GroupInput {
            id: None,
            name: name.into(),
            color: None,
            defaults: Some(GroupDefaults { mute_on_launch, ..Default::default() }),
        })
        .unwrap()
        .id
    };
    let (unset, on, off) = (group("unset", None), group("on", Some(true)), group("off", Some(false)));
    let ids = [add(&db, 1), add(&db, 2), add(&db, 3), add(&db, 4)];
    let [both, only_mute, broken, outside] = ids;
    for id in ids {
        db.set_account_groups(id, &[off, on, unset]).unwrap();
    }
    db.set_account_groups(outside, &[]).unwrap();
    let mute_of = |id| group_mute(&db.account(id).unwrap(), &db.groups().unwrap());
    assert_eq!((mute_of(both), mute_of(outside)), (Some(true), None));

    let own = |profile: Profile| AccountPatch { profile: Some(profile), ..Default::default() };
    let quiet = Profile { mute_on_launch: Some(false), ..Default::default() };
    db.update_account(both, &own(Profile { fps_cap: Some(20), ..quiet.clone() })).unwrap();
    db.update_account(only_mute, &own(quiet.clone())).unwrap();
    db.update_account(outside, &own(quiet.clone())).unwrap();
    db.conn().execute("UPDATE accounts SET profile = 'not json' WHERE id = ?1", [broken]).unwrap();
    assert_eq!(db.clear_group_overrides(on).unwrap(), 3);
    assert_eq!(db.account(both).unwrap().profile, Some(Profile { fps_cap: Some(20), ..Default::default() }));
    assert_eq!(db.account(only_mute).unwrap().profile, None);
    assert_eq!(db.account(outside).unwrap().profile, Some(quiet));
    assert_eq!(db.clear_group_overrides(unset).unwrap(), 0);
}

#[test]
fn group_defaults_fill_what_an_account_leaves_unset() {
    let db = Db::open_in_memory().unwrap();
    let (a, b) = (add(&db, 1), add(&db, 2));
    let group = |name: &str, d: GroupDefaults| {
        db.save_group(&GroupInput { id: None, name: name.into(), color: None, defaults: Some(d) }).unwrap()
    };
    let prefs = crate::model::ClientPrefs { anti_afk: false, ..Default::default() };
    let first = group(
        "first",
        GroupDefaults { fps_cap: Some(30), full_quality: Some(false), client: Some(prefs), ..Default::default() },
    );
    let second = group(
        "second",
        GroupDefaults {
            fps_cap: Some(60),
            full_quality: Some(true),
            launch_args: Some("  -x ".into()),
            allow_disconnect: Some(true),
            rejoin_same_server: Some(true),
            ..Default::default()
        },
    );
    assert_eq!(second.defaults.launch_args.as_deref(), Some("-x"), "trimmed");
    db.set_account_groups(a, &[second.id, first.id]).unwrap();

    let e = db.effective(a).unwrap();
    assert_eq!(
        (e.fps_cap, e.full_quality, e.launch_args.as_deref(), e.allow_disconnect, e.discord_muted),
        (Some(30), false, Some("-x"), true, false)
    );
    assert_eq!(e.client_limits, Some(prefs));
    assert!(e.rejoin_same_server && !db.account(a).unwrap().rejoin_same_server);
    assert!(db.full_quality_accounts().unwrap().is_empty(), "the first group says no");
    assert_eq!(db.account(a).unwrap().fps_cap, None);
    assert_eq!(db.effective(b).unwrap(), db.account(b).unwrap());

    let on = crate::model::ClientPrefs::default();
    db.remember_client_prefs(a, on).unwrap();
    assert_eq!(db.effective(a).unwrap().client_limits, Some(on), "the account's own choice beats the group's");
    db.remember_client_prefs(a, prefs).unwrap();
    assert_eq!(db.account(a).unwrap().client_limits, None, "what the group gives anyway isn't stored");
    db.remember_client_prefs(b, on).unwrap();
    assert_eq!(db.account(b).unwrap().client_limits, None, "nor is the default");

    db.update_account(a, &patch(|p| p.fps_cap = Some(15))).unwrap();
    db.update_account(a, &patch(|p| p.full_quality = Some(true))).unwrap();
    let e = db.effective(a).unwrap();
    assert_eq!((e.fps_cap, e.full_quality), (Some(15), true));
    assert_eq!(db.full_quality_accounts().unwrap(), [a]);

    db.update_account(a, &patch(|p| p.full_quality = Some(false))).unwrap();
    db.set_account_groups(a, &[second.id]).unwrap();
    db.set_account_groups(b, &[second.id]).unwrap();
    assert_eq!(db.full_quality_accounts().unwrap(), [a, b]);
    db.set_group_defaults(
        second.id,
        &GroupDefaults {
            fps_cap: Some(0),
            launch_args: Some(" ".into()),
            client: Some(Default::default()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(db.groups().unwrap().iter().find(|g| g.id == second.id).unwrap().defaults, GroupDefaults::default());
    assert!(db.full_quality_accounts().unwrap().is_empty());

    let fav = db.save_favourite(None, "f", b"target", &[], false).unwrap();
    db.set_favourite_options(
        fav,
        &crate::model::FavouriteOptions { group_ids: vec![first.id, second.id], ..Default::default() },
    )
    .unwrap();
    db.remove_group(second.id).unwrap();
    assert_eq!(db.favourites().unwrap()[0].options.group_ids, [first.id]);
    db.remove_group(first.id).unwrap();
    assert!(db.favourites().unwrap()[0].options.group_ids.is_empty());
}
#[test]
fn activity_is_read_page_by_page_and_only_for_the_asked_accounts() {
    let db = Db::open_in_memory().unwrap();
    let (a, b) = (add(&db, 1), add(&db, 2));
    assert_eq!(db.events_page(0, None, None, None, 100).unwrap(), (vec![], None));
    {
        let mut c = db.conn();
        let tx = c.transaction().unwrap();
        for n in 0..50_000_i64 {
            let account = [Some(a), Some(b), None][(n % 3) as usize];
            let kind = if n % 10 == 0 { "crash" } else { "launch" };
            tx.execute(
                "INSERT INTO events (stream, at, account_id, kind) VALUES ('activity', ?1, ?2, ?3)",
                params![n, account, kind],
            )
            .unwrap();
        }
        tx.execute("INSERT INTO events (stream, at, kind) VALUES ('activity', 60000, 'from_the_future')", []).unwrap();
        tx.commit().unwrap();
    }
    let (first, next) = db.events_page(0, None, None, None, 100).unwrap();
    assert_eq!((first.len(), first[0].at), (99, 49_999), "an unknown kind takes a place but isn't shown");
    let (second, _) = db.events_page(0, next, None, None, 100).unwrap();
    assert_eq!((second.len(), second[0].at), (100, first[98].at - 1));
    let (mut seen, mut before) = (0, None);
    loop {
        let (page, next) = db.events_page(0, before, Some(&[a]), Some(ActivityKind::Crash), 100).unwrap();
        assert!(page.iter().all(|e| e.account_id == Some(a) && e.kind == ActivityKind::Crash));
        seen += page.len();
        before = next;
        if next.is_none() {
            break;
        }
    }
    assert_eq!(seen, (0..50_000).filter(|n| n % 30 == 0).count());
    assert!(db.events_page(0, None, Some(&[]), None, 100).unwrap().0.is_empty());
    assert!(db.events_page(49_990, None, None, None, 100).unwrap().0.len() < 12, "older than asked stays out");
}

#[test]
fn playtime_by_day_has_every_day_and_only_the_asked_accounts() {
    const DAY: i64 = 86_400_000;
    let db = Db::open_in_memory().unwrap();
    let (a, b) = (add(&db, 1), add(&db, 2));
    let now = 1_766_400_000_000;
    db.add_playtime(&[(a, 7, 1_000), (b, 7, 500)], now).unwrap();
    db.add_playtime(&[(a, 9, 200)], now - 3 * DAY).unwrap();
    db.add_playtime(&[(a, 9, 900)], now - 20 * DAY).unwrap();
    let ms = |accounts: Option<&[i64]>| {
        db.playtime_by_day(now, 5, accounts).unwrap().into_iter().map(|d| d.1).collect::<Vec<_>>()
    };
    assert_eq!(ms(None), [0, 200, 0, 0, 1_500]);
    assert_eq!((ms(Some(&[b])), ms(Some(&[]))), (vec![0, 0, 0, 0, 500], vec![0; 5]));
    assert!(db.playtime_by_day(now, 5, None).unwrap().is_sorted_by(|x, y| x.0 < y.0));
}

#[test]
fn playtime_adds_up_and_goes_with_its_account() {
    let db = Db::open_in_memory().unwrap();
    let (a, b) = (add(&db, 1), add(&db, 2));
    db.add_playtime(&[(a, 7, 1_000), (b, 7, 500)], 10).unwrap();
    db.add_playtime(&[(a, 7, 2_000), (a, 9, 300), (9_999, 7, 1)], 20).unwrap();
    let rows = db.playtime().unwrap();
    let row =
        |acc, place| rows.iter().find(|r| r.account_id == acc && r.place_id == place).map(|r| (r.ms, r.last_played));
    assert_eq!(row(a, 7), Some((3_000, 20)), "added up, last played moves on");
    assert_eq!((row(b, 7), row(a, 9)), (Some((500, 10)), Some((300, 20))));
    assert_eq!(rows.len(), 3, "a removed account's time is skipped");
    assert_eq!(rows[0].ms, 3_000, "most played first");
    db.remove_accounts(&[a]).unwrap();
    assert!(db.playtime().unwrap().iter().all(|r| r.account_id == b), "goes with its account");
}

#[test]
fn playtime_is_also_kept_by_day_for_90_days() {
    let db = Db::open_in_memory().unwrap();
    let a = add(&db, 1);
    const DAY: i64 = 86_400_000;
    let then = 1_700_000_000_000 / DAY * DAY + DAY / 2;
    db.add_playtime(&[(a, 7, 1_000), (a, 9, 500), (9_999, 7, 1)], then).unwrap();
    let days = db.playtime_days().unwrap();
    assert_eq!(
        (days.len(), days[0].account_id, days[0].ms),
        (1, a, 1_500),
        "both places on one day, no row for a removed account"
    );
    assert!((20_231_114..=20_231_115).contains(&days[0].day), "{}", days[0].day);
    db.add_playtime(&[(a, 7, 200)], then + 89 * DAY).unwrap();
    assert_eq!(db.playtime_days().unwrap().len(), 2, "89 days back is kept");
    db.add_playtime(&[(a, 7, 300)], then + 100 * DAY).unwrap();
    let days = db.playtime_days().unwrap();
    assert_eq!(
        days.iter().map(|d| d.ms).collect::<Vec<_>>(),
        [200, 300],
        "older than 90 days is dropped, oldest first"
    );
    db.add_playtime(&[(a, 7, 89_000)], then + 100 * DAY).unwrap();
    let cells = db.playtime_day_cells().unwrap();
    assert_eq!(cells[1][1..], ["user1", "1"].map(String::from), "89.3 s is a minute");
    assert!(cells[1][0].starts_with("2024-02-2"), "{}", cells[1][0]);
}

#[test]
fn an_accounts_profile_is_kept_and_an_empty_one_removes_it() {
    let db = Db::open_in_memory().unwrap();
    let (id, other) = (add(&db, 1), add(&db, 2));
    let p = crate::performance::Profile { fps_cap: Some(10), tiny_on_launch: Some(true), ..Default::default() };
    db.update_account(id, &AccountPatch { profile: Some(p.clone()), ..Default::default() }).unwrap();
    assert_eq!(db.account(id).unwrap().profile, Some(p.clone()));
    assert_eq!(db.account(other).unwrap().profile, None);
    assert_eq!(db.account_profiles().unwrap(), [(id, p)].into());
    db.update_account(id, &AccountPatch { profile: Some(Default::default()), ..Default::default() }).unwrap();
    assert_eq!(db.account(id).unwrap().profile, None);
    assert!(db.account_profiles().unwrap().is_empty());
}

#[test]
fn game_rules_are_kept_replaced_and_removed() {
    let db = Db::open_in_memory().unwrap();
    let p = crate::performance::Profile { fps_cap: Some(10), ..Default::default() };
    db.set_game_rule(7, "Farm", &p).unwrap();
    db.set_game_rule(8, "Other", &Default::default()).unwrap();
    assert_eq!(
        db.game_rules().unwrap()[&7],
        crate::model::GameRule { universe_id: 7, name: "Farm".into(), profile: p }
    );
    let q = crate::performance::Profile { tiny_on_launch: Some(true), ..Default::default() };
    db.set_game_rule(7, "Farm 2", &q).unwrap();
    assert_eq!((db.game_rules().unwrap()[&7].name.as_str(), &db.game_rules().unwrap()[&7].profile), ("Farm 2", &q));
    db.conn().execute("UPDATE game_rules SET profile = 'nope' WHERE universe_id = 8", []).unwrap();
    assert_eq!(db.game_rules().unwrap().keys().collect::<Vec<_>>(), [&7], "an unreadable profile counts as none");
    db.remove_game_rule(7).unwrap();
    assert!(!db.game_rules().unwrap().contains_key(&7));
}

#[test]
fn custom_flags_are_kept() {
    let db = Db::open_in_memory().unwrap();
    let id = add(&db, 1);
    assert!(db.account(id).unwrap().custom_flags.is_empty());
    let flags: std::collections::BTreeMap<String, String> = [("FIntDebugForceMSAASamples".into(), "2".into())].into();
    db.update_account(id, &AccountPatch { custom_flags: Some(flags.clone()), ..Default::default() }).unwrap();
    assert_eq!(db.account(id).unwrap().custom_flags, flags);
    db.update_account(id, &patch(|p| p.custom_flags = Some(Default::default()))).unwrap();
    assert!(db.account(id).unwrap().custom_flags.is_empty());
}

#[test]
fn events_are_pruned_after_14_days_and_go_with_their_account() {
    let db = Db::open_in_memory().unwrap();
    let (a, b) = (add(&db, 1), add(&db, 2));
    let now = now_ms();
    let ev = |at, account_id, kind| NewEvent { at, account_id, instance_id: Some("i"), kind, detail: Some("why") };
    db.add_event(&ev(now - 15 * 24 * 3_600_000, Some(a), ActivityKind::Crash)).unwrap();
    db.add_event(&ev(now - 3_600_000, Some(a), ActivityKind::Drop)).unwrap();
    db.add_event(&ev(now - 60_000, None, ActivityKind::BatchDone)).unwrap();
    db.add_event(&ev(now, Some(b), ActivityKind::Launch)).unwrap();
    let kinds = |since| db.events(since).unwrap().into_iter().map(|e| e.kind).collect::<Vec<_>>();
    assert_eq!(kinds(0), [ActivityKind::Launch, ActivityKind::BatchDone, ActivityKind::Drop]);
    assert_eq!(kinds(now - 120_000), [ActivityKind::Launch, ActivityKind::BatchDone]);
    db.remove_accounts(&[a]).unwrap();
    assert_eq!(kinds(0), [ActivityKind::Launch, ActivityKind::BatchDone]);
    let cells = db.event_cells().unwrap();
    assert_eq!(cells[1][1..], ["", "batch_done", "i", "why"].map(String::from));
    assert_eq!(cells[0][1], "user2");
}

#[test]
fn security_events_keep_newest_500_and_outlive_their_account() {
    let db = Db::open_in_memory().unwrap();
    let a = add(&db, 1);
    db.add_security_event(SecurityEventKind::CookieRevealed, Some(a), None, 1).unwrap();
    for i in 0..500 {
        db.add_security_event(SecurityEventKind::UnlockFailed, None, Some(&i.to_string()), i).unwrap();
    }
    db.add_event(&NewEvent {
        at: now_ms(),
        account_id: None,
        instance_id: None,
        kind: ActivityKind::Woke,
        detail: None,
    })
    .unwrap();
    let all = db.security_events().unwrap();
    assert_eq!(all.len(), 500);
    assert_eq!((all[0].detail.as_deref(), all[499].detail.as_deref()), (Some("499"), Some("0")));
    assert_eq!(db.events(0).unwrap().len(), 1, "the activity stream is left alone");
    db.add_security_event(SecurityEventKind::DeviceApproved, Some(a), Some("Phone"), 2).unwrap();
    db.remove_accounts(&[a]).unwrap();
    let newest = &db.security_events().unwrap()[0];
    assert_eq!(
        (newest.kind, newest.account_id, newest.detail.as_deref()),
        (SecurityEventKind::DeviceApproved, Some(a), Some("Phone"))
    );
}

#[test]
fn account_options_and_crashes() {
    let db = Db::open_in_memory().unwrap();
    let id = add(&db, 1);
    let a = db.account(id).unwrap();
    assert_eq!((a.allow_disconnect, a.launch_args), (false, None));
    db.update_account(id, &patch(|p| p.launch_args = Some("-x".into()))).unwrap();
    db.update_account(id, &patch(|p| p.launch_args = Some("  ".into()))).unwrap();
    assert_eq!(db.account(id).unwrap().launch_args, None);
    db.update_account(id, &patch(|p| p.fps_cap = Some(15))).unwrap();
    assert_eq!(db.account(id).unwrap().fps_cap, Some(15));
    db.update_account(id, &patch(|p| p.fps_cap = Some(0))).unwrap();
    assert_eq!(db.account(id).unwrap().fps_cap, None);

    let log = r"C:\logs\x.log";
    for n in 0..205 {
        db.add_crash(&NewCrash {
            instance_id: "i",
            account_id: id,
            kind: if n % 2 == 0 { CrashKind::Hang } else { CrashKind::Disconnect },
            at: n,
            uptime_ms: 5,
            reason: Some("Reason: 267"),
            place_id: None,
            log_path: (n == 204).then_some(log),
        })
        .unwrap();
    }
    let list = db.crashes().unwrap();
    assert_eq!(list.len(), 200);
    assert_eq!((list[0].at, list[0].kind, list[0].has_log), (204, CrashKind::Hang, true));
    assert_eq!((list[1].kind, list[1].has_log, list[199].at), (CrashKind::Disconnect, false, 5));
    assert_eq!(db.crash_log(list[0].id).unwrap(), log);
    assert_eq!(list[0].verdict, None);
    db.set_crash_verdict("i", "early").unwrap();
    db.set_crash_verdict("no such instance", "hang").unwrap();
    let list = db.crashes().unwrap();
    assert_eq!((list[0].verdict.as_deref(), list[1].verdict.as_deref()), (Some("early"), None));
    let cells = db.crash_cells().unwrap();
    assert_eq!(cells.len(), 200);
    assert_eq!(
        cells[0][1..],
        ["user1", "hang", "0", "", "Reason: 267", "early"].map(String::from),
        "when: {}",
        cells[0][0]
    );
    assert_eq!(cells[0][0].len(), 19, "a local date and time");
    assert!(matches!(db.crash_log(list[1].id), Err(AppError::NotFound)));
    db.remove_accounts(&[id]).unwrap();
    assert!(db.crashes().unwrap().is_empty());
}

#[test]
fn tracked_clients_are_replaced_wholesale() {
    let db = Db::open_in_memory().unwrap();
    assert!(db.tracked().unwrap().is_empty());
    let row = |id: &str| (id.to_owned(), format!("{{\"id\":\"{id}\"}}"));
    db.save_tracked(&[row("a"), row("b")]).unwrap();
    let mut got = db.tracked().unwrap();
    got.sort();
    assert_eq!(got, [row("a").1, row("b").1]);
    db.save_tracked(&[row("b")]).unwrap();
    assert_eq!(db.tracked().unwrap(), [row("b").1]);
    db.save_tracked(&[]).unwrap();
    assert!(db.tracked().unwrap().is_empty());
}

#[test]
fn favourites_crud_and_order() {
    let db = Db::open_in_memory().unwrap();
    let a = db.save_favourite(None, " Sky ", b"t1", &[1, 2], true).unwrap();
    let b = db.save_favourite(None, "VIP", b"t2", &[], false).unwrap();
    assert!(matches!(db.save_favourite(None, "  ", b"x", &[], true), Err(AppError::Invalid(_))));
    assert!(matches!(db.save_favourite(Some(999), "x", b"x", &[], true), Err(AppError::NotFound)));
    let list = db.favourites().unwrap();
    assert_eq!(list.iter().map(|f| (f.id, f.name.as_str())).collect::<Vec<_>>(), vec![(a, "Sky"), (b, "VIP")]);
    assert_eq!(
        (list[0].account_ids.clone(), list[0].in_tray, list[0].target.clone()),
        (vec![1, 2], true, b"t1".to_vec())
    );
    db.save_favourite(Some(a), "Sky 2", b"t3", &[3], false).unwrap();
    let options = crate::model::FavouriteOptions {
        same_server: Some(crate::model::SameServer::RandomPublic),
        fps_cap: Some(30),
        group_ids: vec![4],
        hotkey: "Ctrl+Alt+1".into(),
        profile: Some(crate::performance::Profile {
            fps_cap: Some(20),
            low_graphics: Some(true),
            ..Default::default()
        }),
    };
    db.set_favourite_options(a, &options).unwrap();
    db.save_favourite(Some(a), "Sky 2", b"t3", &[3], false).unwrap();
    let rows = db.favourites().unwrap();
    assert_eq!(rows.iter().find(|f| f.id == a).unwrap().options, options);
    assert_eq!(rows.iter().find(|f| f.id == b).unwrap().options, Default::default());
    db.reorder_favourites(&[b]).unwrap();
    let list = db.favourites().unwrap();
    assert_eq!(list.iter().map(|f| f.id).collect::<Vec<_>>(), vec![b, a]);
    assert_eq!(list[1].name, "Sky 2");
    db.remove_favourite(b).unwrap();
    assert_eq!(db.favourites().unwrap().len(), 1);
}

#[test]
fn vault_record_round_trip() {
    let db = Db::open_in_memory().unwrap();
    let dpapi = VaultRecord { mode: VaultMode::Dpapi, wrapped_key: vec![1, 2, 3], kdf: None };
    db.save_vault_record(&dpapi).unwrap();
    assert_eq!(db.vault_record().unwrap(), Some(dpapi));

    let master = VaultRecord {
        mode: VaultMode::Master,
        wrapped_key: vec![9; 40],
        kdf: Some(Kdf { salt: vec![7; 16], m_kib: 65536, t: 3, p: 4 }),
    };
    db.save_vault_record(&master).unwrap();
    assert_eq!(db.vault_record().unwrap(), Some(master));
    let rows: i64 = db.conn().query_row("SELECT COUNT(*) FROM vault", [], |r| r.get(0)).unwrap();
    assert_eq!(rows, 1);

    let back = VaultRecord { mode: VaultMode::Dpapi, wrapped_key: vec![4], kdf: None };
    db.save_vault_record(&back).unwrap();
    let salt: Option<Vec<u8>> = db.conn().query_row("SELECT kdf_salt FROM vault", [], |r| r.get(0)).unwrap();
    assert_eq!(salt, None);
    assert_eq!(db.vault_record().unwrap(), Some(back));
}

#[test]
fn cookie_and_status() {
    let db = Db::open_in_memory().unwrap();
    let id = add(&db, 42);
    assert_eq!(db.account_cookie(id).unwrap(), (42, b"blob".to_vec()));
    db.set_cookie(id, b"rotated").unwrap();
    assert_eq!(db.account_cookie(id).unwrap().1, b"rotated".to_vec());

    db.set_status(id, AccountStatus::Invalid, 10, None, None).unwrap();
    let a = db.account(id).unwrap();
    assert_eq!((a.status, a.status_checked_at, a.username.as_str()), (AccountStatus::Invalid, Some(10), "user42"));
    db.set_status(id, AccountStatus::Valid, 11, Some("new"), Some("New")).unwrap();
    let a = db.account(id).unwrap();
    assert_eq!((a.status, a.username.as_str(), a.display_name.as_str()), (AccountStatus::Valid, "new", "New"));

    assert!(matches!(db.account_cookie(404), Err(AppError::NotFound)));
    assert!(matches!(db.set_cookie(404, b"x"), Err(AppError::NotFound)));
    assert!(matches!(db.set_status(404, AccountStatus::Valid, 1, None, None), Err(AppError::NotFound)));

    assert_eq!(db.account(id).unwrap().refreshed_at, None);
    db.set_refreshed(id, 12).unwrap();
    assert_eq!(db.account(id).unwrap().refreshed_at, Some(12));
    assert!(matches!(db.set_refreshed(404, 1), Err(AppError::NotFound)));

    assert_eq!((db.account(id).unwrap().standing, db.account(id).unwrap().standing_until), (Standing::Unknown, None));
    db.set_standing(id, Standing::Banned, Some(99)).unwrap();
    let a = db.account(id).unwrap();
    assert_eq!((a.standing, a.standing_until), (Standing::Banned, Some(99)));
    assert!(matches!(db.set_standing(404, Standing::Good, None), Err(AppError::NotFound)));
}

#[test]
fn set_meta_and_groups_for_import() {
    let db = Db::open_in_memory().unwrap();
    let id = add(&db, 1);
    let meta = AccountMeta { alias: "a".into(), notes: "b".into(), favourite: true };
    db.set_meta(id, &meta).unwrap();
    let g = db.group_by_name_or_create("G", None).unwrap();
    db.set_account_groups(id, &[g, g]).unwrap();
    let a = db.account(id).unwrap();
    assert_eq!((a.alias.as_str(), a.notes.as_str(), a.favourite), ("a", "b", true));
    assert_eq!(a.group_ids, vec![g]);
    db.set_account_groups(id, &[]).unwrap();
    assert!(db.account(id).unwrap().group_ids.is_empty());
    assert!(matches!(db.set_meta(404, &meta), Err(AppError::NotFound)));
    assert!(matches!(db.set_account_groups(404, &[g]), Err(AppError::NotFound)));
}

#[test]
fn wal_read_pool_and_settings_cache_handle_concurrent_readers_and_writers() {
    let dir = std::env::temp_dir().join(format!("roalt-e17-{}", uuid::Uuid::new_v4()));
    let path = dir.join("roalt.db");
    let db = Arc::new(Db::open(&path).unwrap());
    assert_eq!(db.readers.len(), 3);
    for i in 1..=50 {
        add(&db, i);
    }
    let mut threads = Vec::new();
    for _ in 0..8 {
        let db = db.clone();
        threads.push(std::thread::spawn(move || {
            for _ in 0..40 {
                assert!(db.accounts().unwrap().len() >= 50);
                let _ = db.settings().unwrap();
                let _ = db.tracked().unwrap();
            }
        }));
    }
    let writer_db = db.clone();
    let writer = std::thread::spawn(move || {
        for i in 0..20 {
            let mut s = writer_db.settings().unwrap();
            s.launch_delay_ms = 2000 + i * 100;
            writer_db.save_settings(&s).unwrap();
            writer_db.save_tracked(&[("inst-1".into(), format!("{{\"n\":{i}}}"))]).unwrap();
        }
    });
    writer.join().unwrap();
    for t in threads {
        t.join().unwrap();
    }
    assert_eq!(db.settings().unwrap().launch_delay_ms, 3900);
    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
}

fn timetable_rule(accounts: &[i64], favourites: &[i64]) -> TimetableRow {
    TimetableRow {
        id: 0,
        account_ids: accounts.to_vec(),
        favourite_ids: favourites.to_vec(),
        minute_of_day: 600,
        every_days: 1,
        starts_on: 2_461_400,
        start_closed: true,
        enabled: true,
        last_run_day: None,
        last_run: None,
    }
}

#[test]
fn a_database_from_before_the_timetable_opens_with_an_empty_one() {
    let mut conn = Connection::open_in_memory().unwrap();
    migrations().to_version(&mut conn, 27).unwrap();
    conn.execute("INSERT INTO settings (key, value) VALUES ('kept', 'yes')", []).unwrap();
    let db = Db::init(conn, None).unwrap();
    assert_eq!(db.setting_value("kept").unwrap().as_deref(), Some("yes"));
    assert!(db.timetable().unwrap().is_empty());
}

#[test]
fn a_timetable_rule_loses_what_is_deleted_and_stops_when_nothing_is_left() {
    let db = Db::open_in_memory().unwrap();
    let (a, b) = (add(&db, 1), add(&db, 2));
    let [x, y, z] = ["X", "Y", "Z"].map(|name| db.save_favourite(None, name, b"t", &[], false).unwrap());
    let long = db.timetable_add(&timetable_rule(&[b, a], &[z, x, y])).unwrap();
    let short = db.timetable_add(&timetable_rule(&[a], &[x])).unwrap();
    let rule = |id| db.timetable().unwrap().into_iter().find(|r| r.id == id).unwrap();

    db.remove_favourite(x).unwrap();
    assert_eq!((rule(long).favourite_ids, rule(long).enabled), (vec![z, y], true));
    assert_eq!((rule(short).favourite_ids, rule(short).enabled), (vec![], false));

    db.remove_accounts(&[a]).unwrap();
    assert_eq!((rule(long).account_ids, rule(long).enabled), (vec![b], true));
    db.remove_accounts(&[b]).unwrap();
    assert_eq!((rule(long).account_ids, rule(long).enabled), (vec![], false));

    db.timetable_remove(long).unwrap();
    assert_eq!(db.timetable().unwrap().len(), 1);
}

#[test]
fn a_timetable_rule_keeps_its_last_run_when_it_is_changed() {
    let db = Db::open_in_memory().unwrap();
    let id = db.timetable_add(&timetable_rule(&[1], &[1])).unwrap();
    let run = crate::model::TimetableRun { at: 5, favourite: "X".into(), moved: 1, skipped: vec![2] };
    db.timetable_claim_day(id, 2_461_400).unwrap();
    db.timetable_finish(id, &run).unwrap();
    db.timetable_change(&TimetableRow { id, minute_of_day: 700, ..timetable_rule(&[1], &[1]) }).unwrap();
    let rule = db.timetable().unwrap().remove(0);
    assert_eq!((rule.minute_of_day, rule.last_run), (700, Some(run)));
    assert!(matches!(db.timetable_change(&timetable_rule(&[1], &[1])), Err(AppError::NotFound)));
}
