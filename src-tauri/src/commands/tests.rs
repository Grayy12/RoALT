use super::browse::game_info_of;
use super::cookies::{find_cookies, ram_accounts};
use super::settings::is_image;
use super::timers::{CLOSE_AT_KEY, close_at_secs, pending_close_at, shutdown_secs};
use super::{normalize_cookie, now_ms};
use crate::model::GameInfo;
use crate::roblox_api::types::GameDetails;

#[test]
fn private_server_targets_are_not_shareable() {
    use crate::model::LaunchTarget as T;
    let yes = [
        T::Place { place_id: 1, launch_data: None },
        T::Server { place_id: 1, job_id: "j".into() },
        T::Universe { universe_id: 1 },
        T::FollowUser { user_id: 1 },
        T::Home,
    ];
    let no = [
        T::PrivateLink { place_id: 1, link_code: "c".into() },
        T::PrivateAccess { place_id: 1, access_code: "c".into() },
        T::ShareLink { code: "c".into(), link_type: "Server".into() },
        T::ShareLinkV2 { code: "c".into() },
    ];
    assert!(yes.iter().all(crate::commands::backups::shareable));
    assert!(!no.iter().any(crate::commands::backups::shareable));
}

#[test]
fn portable_settings_drop_this_pcs_own() {
    let v = crate::commands::backups::portable_settings(
        serde_json::json!({ "remote": {}, "launchMonitor": "x", "onboarded": true, "advancedMode": true, "autoBackup": {}, "bootstrapper": "x", "clientCpu": 2, "fpsCap": 20 }),
    );
    assert_eq!(v, serde_json::json!({ "fpsCap": 20 }));
    let all = serde_json::to_string(&crate::commands::backups::portable_settings(
        serde_json::to_value(crate::model::Settings::default()).unwrap(),
    ))
    .unwrap()
    .to_lowercase();
    for secret in ["remote", "relay", "webhook", "cookie", "password"] {
        assert!(!all.contains(secret), "{secret} would travel in a config file");
    }
}

#[test]
fn changed_keys_are_the_differing_portable_ones() {
    let here = serde_json::json!({ "fpsCap": 60, "language": "en", "lowGraphics": false, "onboarded": true, "remote": { "enabled": false } });
    let file = serde_json::json!({ "fpsCap": 20, "language": "en", "lowGraphics": false, "onboarded": false, "remote": { "enabled": true }, "unknown": 1 });
    assert_eq!(crate::commands::backups::changed_keys(&here, &file), ["fpsCap"]);
}

#[test]
fn tail_keeps_the_last_lines() {
    let path = std::env::temp_dir().join(format!("roalt-tail-{}.log", uuid::Uuid::new_v4()));
    assert!(crate::commands::app_data::tail(&path, 5).unwrap().is_empty());
    std::fs::write(&path, "a\nb\nc\nd\n").unwrap();
    assert_eq!(crate::commands::app_data::tail(&path, 2).unwrap(), ["c", "d"]);
    assert_eq!(crate::commands::app_data::tail(&path, 10).unwrap(), ["a", "b", "c", "d"]);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn game_search_takes_2_to_50_characters() {
    assert_eq!(super::browse::search_query("  blox fruits ").unwrap(), "blox fruits");
    assert!(super::browse::search_query("ab").is_ok());
    assert!(super::browse::search_query(&"é".repeat(50)).is_ok());
    for bad in ["", "a", "  a  "] {
        assert!(super::browse::search_query(bad).is_err(), "{bad:?}");
    }
    assert!(super::browse::search_query(&"a".repeat(51)).is_err());
}

#[test]
fn memory_pressure_close_is_off_or_80_to_98() {
    let set = |p| {
        super::performance::apply_performance(
            &mut crate::model::Settings::default(),
            &crate::model::SettingsPatch { mem_pressure_close_pct: Some(p), ..Default::default() },
        )
    };
    for ok in [0, 80, 98] {
        assert!(set(ok).is_ok(), "{ok}");
    }
    for bad in [1, 79, 99, 100] {
        assert!(set(bad).is_err(), "{bad}");
    }
}

#[test]
fn recovery_file_holds_only_a_code() {
    assert!(super::vault::recovery_file_text("abc def 234").unwrap().contains("ABC-DEF-234"));
    for other in ["", "ABC-DEF-23", "ABC-DEF-230", "cookie=_|WARNING:-DO-NOT-SHARE", "ABC-DEF-234\nand more"] {
        assert!(
            matches!(super::vault::recovery_file_text(other), Err(crate::error::AppError::Invalid(_))),
            "{other:?}"
        );
    }
}

#[test]
fn servers_estimate_rounds_up_and_needs_a_size() {
    use super::browse::servers_estimate;
    assert_eq!(servers_estimate(0, 12), Some(0));
    assert_eq!(servers_estimate(1, 12), Some(1));
    assert_eq!(servers_estimate(24, 12), Some(2));
    assert_eq!(servers_estimate(25, 12), Some(3));
    assert_eq!(servers_estimate(25, 0), None);
    assert_eq!(servers_estimate(-3, 12), Some(0));
}

fn roli(value: Option<i64>) -> crate::model::RolimonsItem {
    crate::model::RolimonsItem {
        name: String::new(),
        rap: None,
        value,
        demand: Some(2),
        trend: None,
        projected: false,
        hyped: false,
        rare: false,
        acronym: None,
    }
}

#[test]
fn value_of_adds_copies_and_falls_back_to_rap() {
    use super::limiteds::{Holdings, TOP_ITEMS, value_of};
    use crate::roblox_api::types::Holding;
    let hold = |asset_id, copies, rap| Holding { asset_id, name: format!("item {asset_id}"), copies, rap };
    let held =
        Holdings { fetched_at: 5, partial: false, items: vec![hold(1, 2, 100), hold(2, 1, 1_000), hold(3, 1, 50)] };

    let v = value_of(&held, None);
    assert_eq!(
        (v.count, v.rap, v.value, v.fetched_at, v.partial),
        (4, 1_250, None, 5, false),
        "RAP of every copy; no value without Rolimons"
    );
    assert_eq!(v.top.iter().map(|i| i.asset_id).collect::<Vec<_>>(), [2, 1, 3], "by worth each");

    let list = std::collections::HashMap::from([(1, roli(Some(900))), (2, roli(None))]);
    let v = value_of(&held, Some(&list));
    assert_eq!(v.value, Some(2 * 900 + 1_000 + 50));
    assert_eq!(v.rap, 1_250, "RAP stays Roblox's");
    assert_eq!(v.top.iter().map(|i| i.asset_id).collect::<Vec<_>>(), [2, 1, 3]);
    assert!(v.top[2].rolimons.is_none() && v.top[1].rolimons.as_ref().is_some_and(|r| r.value == Some(900)));

    let many = Holdings { fetched_at: 0, partial: true, items: (1..=15).map(|i| hold(i, 1, i * 10)).collect() };
    let v = value_of(&many, None);
    assert_eq!((v.top.len(), v.top[0].asset_id, v.count, v.partial), (TOP_ITEMS, 15, 15, true));
    assert!(!crate::model::Settings::default().rolimons_values, "Rolimons is off until turned on");
}

#[test]
fn looks_keep_only_plain_colours() {
    use super::settings::{LOOK_MAX, checked_look};
    use crate::model::Look;
    let look = |pairs: &[(&str, &str)]| Look {
        colors: pairs.iter().map(|(k, v)| ((*k).into(), (*v).into())).collect(),
        ..Look::default()
    };
    let ok = checked_look(look(&[("ground", "#0A1B2C"), ("fg-2", "#ffffff")])).unwrap();
    assert_eq!(ok.colors["ground"], "#0a1b2c", "stored lower-case");
    for bad in [
        ("ground", "red"),
        ("ground", "#12345"),
        ("ground", "#1234567"),
        ("Ground", "#000000"),
        ("", "#000000"),
        ("a b", "#000000"),
        ("--ground", "#000000x"),
    ] {
        assert!(checked_look(look(&[bad])).is_err(), "{bad:?}");
    }
    let many: Vec<(String, String)> = (0..=LOOK_MAX).map(|i| (format!("t{i}"), "#000000".to_string())).collect();
    assert!(checked_look(Look { colors: many.into_iter().collect(), ..Look::default() }).is_err(), "too many colours");
    assert!(checked_look(Look::default()).is_ok(), "no colours is the base");
}

#[test]
fn knows_images_by_their_bytes() {
    assert!(is_image(&[0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', 0]));
    assert!(is_image(&[0xff, 0xd8, 0xff, 0xe0]));
    assert!(is_image(b"GIF89a"));
    assert!(is_image(b"RIFF\0\0\0\0WEBPVP8 "));
    assert!(!is_image(b"RIFF\0\0\0\0WAVE"));
    assert!(!is_image(b"<svg></svg>"));
    assert!(!is_image(b""));
}

const W: &str = "_|WARNING:-DO-NOT-SHARE-THIS.--Sharing-this-will-allow-someone-to-log-in-as-you-and-to-steal-your-ROBUX-and-items.|_";

#[test]
fn finds_cookies_in_pasted_lists() {
    let (a, b) = (format!("{W}ABC123"), format!("{W}CAEaAh+/x="));
    let text = format!(
        "user:pass:{a}
  {b}  
.ROBLOSECURITY={a};
\"{b}\", other
nothing here
{W}
{a} {b}"
    );
    assert_eq!(find_cookies(&text), [a.clone(), b.clone()]);
    assert_eq!(find_cookies(&format!("{a}:user:pass")), std::slice::from_ref(&a));
    assert_eq!(find_cookies(&format!("{a}\u{201d}\u{200b}")), [a], "a smart quote or zero-width space ends it");
    assert!(find_cookies("no cookies").is_empty());
}

#[test]
fn stored_settings_read_as_a_patch() {
    let json = serde_json::to_value(crate::model::Settings::default()).unwrap();
    let patch: crate::model::SettingsPatch = serde_json::from_value(json).unwrap();
    assert_eq!(patch.fps_cap, Some(crate::model::Settings::default().fps_cap));
    assert_eq!(patch.discord.map(|d| d.sign_in), Some(true));
}

#[test]
fn reads_roblox_account_manager_json() {
    let json = br#"[{"SecurityToken":"tok","Username":"u","Alias":"farm","Description":"note","Group":"Default"},{"SecurityToken":"","Alias":null}]"#;
    let list = ram_accounts(json).unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(
        (list[0].0.as_deref(), list[0].1.alias.as_str(), list[0].1.notes.as_str()),
        (Some("tok"), "farm", "note")
    );
    assert!(list[1].0.is_none() && list[1].1.alias.is_empty());
    assert!(list[0].1.group.is_empty() && list[1].1.group.is_empty(), "RAM's Default, or none, is no group");
    let grouped = ram_accounts(br#"[{"SecurityToken":"tok","Group":"Farm 1"}]"#).unwrap();
    assert_eq!(grouped[0].1.group, "Farm 1");
    let bom = [b"\xEF\xBB\xBF".as_slice(), b"[]"].concat();
    assert!(ram_accounts(&bom).unwrap().is_empty());
    assert!(ram_accounts(b"{}").is_err());
}

#[test]
fn shutdown_delays() {
    let now = 1_000_000_000_000;
    assert_eq!(shutdown_secs(None, Some(3600), now).unwrap(), 3600);
    assert_eq!(shutdown_secs(Some(now + 5_000_000), Some(60), now).unwrap(), 60);
    assert_eq!(shutdown_secs(Some(now + 90_001), None, now).unwrap(), 91);
    for bad in [
        (None, None),
        (None, Some(59)),
        (Some(now - 1000), None),
        (Some(now + 59_000), None),
        (None, Some(7 * 24 * 3600 + 1)),
    ] {
        assert!(shutdown_secs(bad.0, bad.1, now).is_err(), "{bad:?}");
    }
    assert_eq!(shutdown_secs(None, Some(7 * 24 * 3600), now).unwrap(), 7 * 24 * 3600);
}

#[test]
fn close_at_takes_one_minute_to_seven_days() {
    let now = 1_000_000_000_000;
    assert!(close_at_secs(None, Some(59), now).is_err());
    assert_eq!(close_at_secs(None, Some(60), now).unwrap(), 60);
    assert!(close_at_secs(None, None, now).is_err());
}

#[test]
fn a_past_close_at_is_not_pending() {
    let db = crate::storage::Db::open_in_memory().unwrap();
    assert_eq!(pending_close_at(&db), None);
    db.set_setting_value(CLOSE_AT_KEY, Some(&(now_ms() - 1000).to_string())).unwrap();
    assert_eq!(pending_close_at(&db), None);
    let ahead = now_ms() + 60_000;
    db.set_setting_value(CLOSE_AT_KEY, Some(&ahead.to_string())).unwrap();
    assert_eq!(pending_close_at(&db), Some(ahead));
}

#[test]
fn a_favourite_profile_settings_would_refuse_is_refused() {
    let v = crate::model::Settings::default();
    assert!(
        crate::performance::check(&crate::performance::Profile { fps_cap: Some(1), ..Default::default() }, &v).is_err()
    );
    assert!(
        crate::performance::check(&crate::performance::Profile { fps_cap: Some(30), ..Default::default() }, &v).is_ok()
    );
}

#[test]
fn a_backup_with_refused_keys_can_drop_every_one_of_them() {
    let settings = serde_json::to_value(crate::model::Settings::default()).unwrap();
    let mut keys: Vec<&str> =
        settings.as_object().unwrap().keys().map(String::as_str).filter(|k| k.ends_with("Hotkey")).collect();
    let mut dropped = super::backups::GLOBAL_KEYS.to_vec();
    keys.sort_unstable();
    dropped.sort_unstable();
    assert_eq!(keys, dropped);
}

#[test]
fn the_suggested_panic_hotkey_parses() {
    assert!(crate::model::Settings::default().panic_hotkey.is_empty(), "off until the user picks one");
    let k = "Ctrl+Shift+F12";
    assert!(k.parse::<tauri_plugin_global_shortcut::Shortcut>().is_ok(), "{k}");
    assert!("Ctrl+Shift+".parse::<tauri_plugin_global_shortcut::Shortcut>().is_err());
}

#[test]
fn game_info_keeps_the_asked_place() {
    let g = GameDetails {
        universe_id: 994732206,
        root_place_id: 2753915549,
        name: "Blox Fruits".into(),
        creator: "Gamer Robot Inc".into(),
        creator_verified: true,
        playing: 193096,
        visits: 65079604670,
        max_players: 12,
        private_servers: true,
        ..Default::default()
    };
    let info = game_info_of(7449423635, g, Some("https://tr.rbxcdn.com/i".into()));
    let want = GameInfo {
        place_id: 7449423635,
        universe_id: 994732206,
        root_place_id: 2753915549,
        name: "Blox Fruits".into(),
        creator: "Gamer Robot Inc".into(),
        playing: 193096,
        visits: 65079604670,
        max_players: 12,
        icon_url: Some("https://tr.rbxcdn.com/i".into()),
        private_servers: true,
    };
    assert_eq!(info, want);
    assert_eq!(serde_json::from_str::<GameInfo>(&serde_json::to_string(&info).unwrap()).unwrap(), want);
}

#[test]
fn cookie_input_forms() {
    for raw in ["abc123", " abc123 ", "\"abc123\"", ".ROBLOSECURITY=abc123;", "'.ROBLOSECURITY=abc123'"] {
        assert_eq!(normalize_cookie(raw).unwrap().expose(), "abc123", "{raw}");
    }
    assert!(normalize_cookie("").is_err());
    assert!(normalize_cookie("has space").is_err());
    assert!(normalize_cookie(".ROBLOSECURITY=").is_err());
}

#[test]
fn csv_cells_are_quoted_and_never_formulas() {
    assert_eq!(super::history::csv_line(&["a", "b c", ""]), "a,b c,\r\n");
    assert_eq!(
        super::history::csv_line(&["say \"hi\", you", "two\nlines"]),
        "\"say \"\"hi\"\", you\",\"two\nlines\"\r\n"
    );
    assert_eq!(super::history::csv_line(&["=1+1", "-5", "@x", "+1", "a=b"]), "'=1+1,'-5,'@x,'+1,a=b\r\n");
}

mod timetable {
    use crate::commands::instances::already_in;
    use crate::commands::timetable::{MAX_RULES, restore, save, to_backup, valid_backup};
    use crate::error::AppError;
    use crate::launcher::Join;
    use crate::model::TimetableInput;
    use crate::storage::Db;
    use crate::storage::tests::add;
    use crate::timetable::LocalTime;

    const NOW: LocalTime = LocalTime { day: 2_461_400, minute: 540 };

    fn favourite(db: &Db, name: &str) -> i64 {
        db.save_favourite(None, name, b"t", &[], false).unwrap()
    }

    fn input(account_ids: Vec<i64>, favourite_ids: Vec<i64>) -> TimetableInput {
        TimetableInput {
            id: None,
            account_ids,
            favourite_ids,
            minute_of_day: 600,
            every_days: 2,
            start_closed: true,
            enabled: true,
        }
    }

    #[test]
    fn a_rule_needs_an_account_a_favourite_a_time_and_1_to_30_days() {
        let db = Db::open_in_memory().unwrap();
        let (a, f) = (add(&db, 1), favourite(&db, "X"));
        let good = || input(vec![a, a, 404], vec![f, 404, f]);
        let refused = |i: TimetableInput| matches!(save(&db, i, NOW), Err(AppError::Invalid(_)));
        assert!(refused(input(vec![], vec![f])) && refused(input(vec![404], vec![f])));
        assert!(refused(input(vec![a], vec![])) && refused(input(vec![a], vec![404])));
        for minute_of_day in [-1, 1440] {
            assert!(refused(TimetableInput { minute_of_day, ..good() }));
        }
        for every_days in [0, 31] {
            assert!(refused(TimetableInput { every_days, ..good() }));
        }
        assert!(db.timetable().unwrap().is_empty());
        assert!(matches!(save(&db, TimetableInput { id: Some(9), ..good() }, NOW), Err(AppError::NotFound)));

        for _ in 0..MAX_RULES {
            save(&db, good(), NOW).unwrap();
        }
        let rule = db.timetable().unwrap().remove(0);
        assert_eq!((rule.account_ids, rule.favourite_ids), (vec![a], vec![f]), "unknown and doubled ones are left out");
        assert!(refused(good()), "one too many");
        save(&db, TimetableInput { id: Some(rule.id), enabled: false, ..good() }, NOW).unwrap();
        assert!(!db.timetable().unwrap()[0].enabled);
    }

    #[test]
    fn a_backup_brings_rules_back_by_roblox_user_and_favourite_name() {
        let old = Db::open_in_memory().unwrap();
        let (a, b) = (add(&old, 11), add(&old, 12));
        let (x, y) = (favourite(&old, "X"), favourite(&old, "Y"));
        save(&old, input(vec![b, a], vec![y, x]), NOW).unwrap();
        let saved = to_backup(&old, &[(a, 11), (b, 12)].into()).unwrap();
        assert_eq!((&saved[0].user_ids[..], &saved[0].favourites[..]), (&[12, 11][..], &["Y".into(), "X".into()][..]));
        assert!(valid_backup(&saved));

        let new = Db::open_in_memory().unwrap();
        add(&new, 99);
        let (b, a) = (add(&new, 12), add(&new, 11));
        let (x, y) = (favourite(&new, "X"), favourite(&new, "Y"));
        restore(&new, &saved, NOW).unwrap();
        restore(&new, &saved, NOW).unwrap();
        let rules = new.timetable().unwrap();
        assert_eq!(rules.len(), 1, "a second import adds nothing");
        assert_eq!((&rules[0].account_ids, &rules[0].favourite_ids), (&vec![b, a], &vec![y, x]));
        assert_eq!((rules[0].minute_of_day, rules[0].every_days, rules[0].enabled), (600, 2, true));

        let bare = Db::open_in_memory().unwrap();
        restore(&bare, &saved, NOW).unwrap();
        assert!(!bare.timetable().unwrap()[0].enabled, "it has nobody to move");
        let mut bad = saved.clone();
        bad[0].every_days = 0;
        assert!(!valid_backup(&bad));
    }

    #[test]
    fn an_account_in_the_server_it_should_go_to_has_arrived() {
        let job = |id: &str| Join::Job { place_id: 1, job_id: id.into() };
        assert!(already_in(&job("AB-1"), "ab-1") && !already_in(&job("ab-2"), "ab-1"));
        assert!(!already_in(&Join::Game { place_id: 1, launch_data: None }, "ab-1"));
    }
}
