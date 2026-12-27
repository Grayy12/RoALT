use super::*;

const PASSWORD: &str = "backup pass";

fn tmp_path() -> PathBuf {
    std::env::temp_dir().join(format!("roalt-test-{}.roalt", uuid::Uuid::new_v4()))
}

fn sample() -> BackupPayload {
    BackupPayload {
        favourites: vec![BackupFavourite {
            name: "Sky".into(),
            target: crate::model::LaunchTarget::Place { place_id: 1, launch_data: None },
            user_ids: vec![42],
            in_tray: true,
            options: crate::model::FavouriteOptions {
                profile: Some(crate::performance::Profile { fps_cap: Some(30), ..Default::default() }),
                ..Default::default()
            },
            groups: Vec::new(),
        }],
        game_rules: Vec::new(),
        remote_plus_key: None,
        timetable: vec![BackupTimetableRule {
            user_ids: vec![42],
            favourites: vec!["Sky".into()],
            minute_of_day: 600,
            every_days: 2,
            starts_on: 2_461_400,
            start_closed: true,
            enabled: true,
        }],
        settings: Some(serde_json::json!({ "fpsCap": 30 })),
        discord_webhook: Some(Zeroizing::new("https://discord.com/api/webhooks/1/x".into())),
        version: 1,
        exported_at: 1_700_000_000,
        accounts: vec![BackupAccount {
            user_id: 42,
            username: "builder".into(),
            display_name: "Builder".into(),
            alias: "main".into(),
            notes: String::new(),
            favourite: true,
            sort_order: 0,
            groups: vec!["Mains".into()],
            cookie: Zeroizing::new("fake-cookie".into()),
            allow_disconnect: Some(true),
            rejoin_same_server: Some(true),
            launch_args: Some("--x".into()),
            discord_muted: true,
            fps_cap: Some(30),
            full_quality: true,
            main: true,
            custom_flags: Some([("FFlagDebugSkyGray".into(), "True".into())].into()),
            profile: Some(crate::performance::Profile { fps_cap: Some(10), ..Default::default() }),
        }],
        groups: vec![BackupGroup { name: "Mains".into(), color: None, sort_order: 0, defaults: None }],
    }
}

#[test]
fn older_backups_have_no_custom_flags() {
    let mut v = serde_json::to_value(&sample().accounts[0]).unwrap();
    v.as_object_mut().unwrap().remove("customFlags");
    v.as_object_mut().unwrap().remove("profile");
    let a: BackupAccount = serde_json::from_value(v).unwrap();
    assert!(a.custom_flags.is_none(), "None keeps the account's own flags on import");
    assert!(a.profile.is_none(), "and its own profile");
}

#[test]
fn round_trip_and_wrong_password() {
    let path = tmp_path();
    write(&path, PASSWORD, &sample()).unwrap();
    let tmp_left = PathBuf::from(format!("{}.tmp", path.display())).exists();
    let back = read(&path, PASSWORD);
    let wrong = read(&path, "other pass");
    let _ = fs::remove_file(&path);

    assert!(!tmp_left);
    let back = back.unwrap();
    assert_eq!((back.version, back.exported_at), (1, 1_700_000_000));
    assert_eq!(back.accounts[0].cookie.as_str(), "fake-cookie");
    assert_eq!(back.accounts[0].groups, ["Mains"]);
    assert_eq!(back.accounts[0].custom_flags.as_ref().unwrap()["FFlagDebugSkyGray"], "True");
    assert_eq!(back.groups[0].name, "Mains");
    assert_eq!(back.favourites[0].options.profile.as_ref().unwrap().fps_cap, Some(30));
    assert_eq!(back.timetable, sample().timetable);
    assert_eq!(back.settings.unwrap()["fpsCap"], 30);
    assert_eq!(back.discord_webhook.unwrap().as_str(), "https://discord.com/api/webhooks/1/x");
    assert!(matches!(wrong, Err(AppError::WrongPassword)));
}

#[test]
fn a_backup_with_the_removed_macros_still_reads() {
    let old: BackupPayload = serde_json::from_str(r#"{"version":1,"exportedAt":5,"accounts":[],"groups":[],"favourites":[],"macros":[{"name":"x","body":"Send 'w'"}]}"#).unwrap();
    assert_eq!(old.exported_at, 5);
    assert!(old.settings.is_none() && old.discord_webhook.is_none(), "a backup from before settings were in it");
    assert!(old.timetable.is_empty());
}

#[test]
fn rejects_files_that_are_not_backups() {
    let path = tmp_path();
    write(&path, PASSWORD, &sample()).unwrap();
    let good = fs::read(&path).unwrap();
    let check = |bytes: &[u8]| {
        fs::write(&path, bytes).unwrap();
        read(&path, PASSWORD)
    };
    let mut bad_magic = good.clone();
    bad_magic[0] = b'X';
    let mut absurd_cost = good.clone();
    absurd_cost[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
    let rejected = [check(&bad_magic), check(&good[..30]), check(&absurd_cost), check(b"")];
    let cut_body = check(&good[..good.len() - 1]);
    let _ = fs::remove_file(&path);

    for r in rejected {
        assert!(matches!(r, Err(AppError::Invalid(m)) if m == "This isn't a RoALT backup."));
    }
    assert!(matches!(cut_body, Err(AppError::WrongPassword)));
}

fn config() -> ConfigFile {
    let mut b = sample();
    b.favourites.push(BackupFavourite {
        name: "Follow".into(),
        target: crate::model::LaunchTarget::FollowUser { user_id: 7 },
        user_ids: Vec::new(),
        in_tray: false,
        options: Default::default(),
        groups: vec!["Mains".into()],
    });
    b.favourites.push(BackupFavourite {
        name: "Home page".into(),
        target: crate::model::LaunchTarget::Home,
        user_ids: Vec::new(),
        in_tray: false,
        options: Default::default(),
        groups: Vec::new(),
    });
    ConfigFile {
        format: CONFIG_FORMAT.into(),
        version: 1,
        exported_at: 5,
        groups: b.groups,
        favourites: b.favourites,
        settings: serde_json::json!({ "fpsCap": 20, "language": "de" }),
    }
}

#[test]
fn config_round_trips_and_wrong_formats_are_refused() {
    let back = parse_config(&serde_json::to_vec(&config()).unwrap()).unwrap();
    assert_eq!(
        (back.favourites.len(), back.groups[0].name.as_str(), back.settings["fpsCap"].as_u64()),
        (3, "Mains", Some(20))
    );
    assert_eq!(back.favourites[0].options.profile.as_ref().unwrap().fps_cap, Some(30));
    assert_eq!(back.favourites[2].target, crate::model::LaunchTarget::Home);
    let other = |format: &str, version: u32| {
        serde_json::to_vec(&ConfigFile { format: format.into(), version, ..config() }).unwrap()
    };
    for bytes in [other("roalt-backup", 1), other(CONFIG_FORMAT, 2), b"{}".to_vec(), b"not json".to_vec()] {
        assert!(matches!(parse_config(&bytes), Err(AppError::Invalid(m)) if m == "This isn't a RoALT settings file."));
    }
}

#[test]
fn a_config_file_carries_no_secrets() {
    let text = String::from_utf8(serde_json::to_vec(&config()).unwrap()).unwrap().to_lowercase();
    for secret in ["cookie", "webhook", "linkcode", "accesscode"] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }
}
