use super::*;
use crate::model::{BulkStage, FavouriteOptions, SameServer};

pub fn account(id: i64, alias: &str) -> AccountSummary {
    AccountSummary {
        id,
        user_id: 9,
        username: "alt_one".into(),
        display_name: "Alt".into(),
        alias: alias.into(),
        notes: "NOTE_SECRET".into(),
        favourite: false,
        sort_order: 0,
        group_ids: vec![1],
        status: AccountStatus::Valid,
        status_checked_at: None,
        created_at: 0,
        allow_disconnect: false,
        launch_args: Some("--ARGS_SECRET".into()),
        discord_muted: false,
        fps_cap: None,
        full_quality: false,
        main: false,
        custom_flags: [("FFlagSECRET".to_owned(), "1".to_owned())].into(),
        client_limits: None,
        profile: Some(Default::default()),
        refreshed_at: None,
        standing: Default::default(),
        standing_until: None,
        rejoin_same_server: false,
    }
}

fn instance() -> Instance {
    Instance {
        pid: 4,
        target: LaunchTarget::PrivateAccess { place_id: 1818, access_code: "ACCESS_SECRET".into() },
        job_id: Some("JOB_SECRET".into()),
        ..Instance::sample()
    }
}

#[test]
fn snapshot_leaves_out_secrets_and_codes() {
    let favourite = Favourite {
        id: 3,
        name: "Farm".into(),
        target: LaunchTarget::PrivateLink { place_id: 1818, link_code: "LINK_SECRET".into() },
        account_ids: vec![1],
        in_tray: false,
        sort_order: 0,
        options: FavouriteOptions::default(),
    };
    let bulk = BulkProgress {
        batch_id: "b".into(),
        target: LaunchTarget::Place { place_id: 1, launch_data: Some("DATA_SECRET".into()) },
        same_server: SameServer::Off,
        delay_ms: 6000,
        job_id: Some("JOB_SECRET".into()),
        items: vec![BulkItem { account_id: 1, user_id: 9, stage: BulkStage::Queued, instance_id: None }],
        stopped: None,
        done: false,
        note: None,
    };
    let group = Group { id: 1, name: "Farmers".into(), color: None, sort_order: 0, defaults: Default::default() };
    let snap = RemoteSnapshot {
        pc_name: "PC".into(),
        app_version: "1".into(),
        role: RemoteRole::Readonly,
        vault_locked: false,
        windows_locked: false,
        accounts: vec![(&account(1, "a")).into()],
        groups: vec![(&group).into()],
        favourites: vec![(&favourite).into()],
        instances: vec![RemoteInstance::of(&instance(), false)],
        metrics: Vec::new(),
        system_usage: None,
        bulk_progress: Some((&bulk).into()),
        shutdown_at: None,
        crashes: Vec::new(),
        tuner: None,
        plus: None,
        limited: false,
        features: FEATURES.to_vec(),
    };
    let json = serde_json::to_string(&RemoteEvent::Snapshot { batch: 0, data: snap }).unwrap();
    for secret in [
        "SECRET",
        "notes",
        "launchArgs",
        "customFlags",
        "profile",
        "linkCode",
        "accessCode",
        "launchData",
        "jobId",
        "defaults",
    ] {
        assert!(!json.contains(secret), "{secret} reached the viewer: {json}");
    }
    assert!(json.contains(r#""target":{"kind":"privateAccess","placeId":1818}"#));
    assert!(json.contains(r#""favourites":[{"id":3,"name":"Farm","placeId":1818}]"#));
}

#[test]
fn older_viewers_get_a_state_and_stage_they_know_for_the_home_page() {
    let client = Instance { target: LaunchTarget::Home, state: InstanceState::AtHome, ..Instance::sample() };
    let sent = serde_json::to_value(RemoteInstance::of(&client, false)).unwrap();
    assert_eq!(sent["target"], serde_json::json!({ "kind": "home", "placeId": null }));
    assert_eq!((&sent["state"], &sent["atHome"]), (&serde_json::json!("inGame"), &serde_json::json!(true)));

    let batch = BulkProgress {
        batch_id: "b".into(),
        target: LaunchTarget::Home,
        same_server: SameServer::Off,
        delay_ms: 2_000,
        job_id: None,
        items: vec![BulkItem { account_id: 1, user_id: 9, stage: BulkStage::AtHome, instance_id: None }],
        stopped: None,
        done: false,
        note: None,
    };
    assert_eq!(RemoteBulk::from(&batch).items[0].stage, BulkStage::InGame);
}

#[test]
fn pages_stay_under_the_budget_and_keep_order() {
    assert_eq!(pages(Vec::<RemoteGroup>::new()).len(), 1);
    let accounts: Vec<RemoteAccount> = (0..3000).map(|i| (&account(i, &"x".repeat(200))).into()).collect();
    let split = pages(accounts.clone());
    assert!(split.len() > 1);
    for page in &split {
        assert!(serde_json::to_vec(page).unwrap().len() <= PAGE_BYTES + 1);
    }
    assert_eq!(split.concat(), accounts);
}

#[test]
fn the_rest_of_a_list_follows_with_its_offsets() {
    let groups: Vec<RemoteGroup> = (0..5000).map(|id| RemoteGroup { id, name: "g".repeat(40) }).collect();
    let mut more = Pages::default();
    let mut got = first_page(groups.clone(), &mut more, page_of(RemotePage::Groups));
    let batch = more.batch;
    assert_ne!(Pages::default().batch, batch, "every carrying event gets a batch of its own");
    let events = more.after(|batch| RemoteEvent::InstancesUpdated { batch, instances: Vec::new() });
    assert!(matches!(events[0], RemoteEvent::InstancesUpdated { batch: b, .. } if b == batch));
    assert!(events.len() > 1);
    for ev in events.into_iter().skip(1) {
        let RemoteEvent::Page { batch: b, offset, page: RemotePage::Groups(items) } = ev else {
            panic!("a groups page")
        };
        assert_eq!((b, offset as usize), (batch, got.len()));
        got.extend(items);
    }
    assert_eq!(got, groups);
    let json =
        serde_json::to_string(&RemoteEvent::Page { batch: 7, offset: 3, page: RemotePage::BulkItems(Vec::new()) })
            .unwrap();
    assert_eq!(json, r#"{"t":"page","batch":7,"offset":3,"page":{"list":"bulkItems","items":[]}}"#);
}

#[test]
fn a_snapshot_of_huge_lists_still_fits_one_frame() {
    let mut more = Pages::default();
    let n = 20_000;
    let long = "\u{1}".repeat(300);
    let crash = Crash {
        id: 1,
        instance_id: "i".into(),
        account_id: 1,
        kind: CrashKind::Crash,
        at: 0,
        uptime_ms: 0,
        reason: Some(long.clone()),
        place_id: None,
        has_log: false,
        verdict: None,
        advice: None,
    };
    let metric = ClientMetrics {
        instance_id: long.clone(),
        pid: 1,
        cpu_pct: Some(1.0 / 3.0),
        memory_mb: 1.0 / 3.0,
        private_mb: 1.0 / 3.0,
        read_bps: None,
        write_bps: None,
        gpu_pct: None,
        gpu_mem_mb: None,
        fps: None,
        fps_low: None,
        frame_why: None,
    };
    let mut inst = instance();
    inst.note = Some(long.clone());
    let item = BulkItem {
        account_id: 1,
        user_id: 1,
        stage: BulkStage::Failed { message: long.clone() },
        instance_id: Some(long.clone()),
    };
    let snap = RemoteSnapshot {
        pc_name: long.chars().take(48).collect(),
        app_version: "1".into(),
        role: RemoteRole::Control,
        vault_locked: false,
        windows_locked: false,
        accounts: first_page(vec![(&account(1, &long)).into(); n], &mut more, accounts_page),
        groups: first_page(vec![RemoteGroup { id: 1, name: long.clone() }; n], &mut more, page_of(RemotePage::Groups)),
        favourites: first_page(
            vec![RemoteFavourite { id: 1, name: long.clone(), place_id: None }; n],
            &mut more,
            page_of(RemotePage::Favourites),
        ),
        instances: first_page(vec![RemoteInstance::of(&inst, true); n], &mut more, page_of(RemotePage::Instances)),
        metrics: first_page(vec![metric; n], &mut more, page_of(RemotePage::Metrics)),
        system_usage: None,
        bulk_progress: Some(RemoteBulk {
            batch_id: "b".into(),
            items: first_page(vec![item; n], &mut more, page_of(RemotePage::BulkItems)),
            done: false,
        }),
        shutdown_at: None,
        crashes: first_page(vec![(&crash).into(); n], &mut more, page_of(RemotePage::Crashes)),
        tuner: None,
        plus: None,
        limited: false,
        features: FEATURES.to_vec(),
    };
    assert!(
        more.after(|batch| RemoteEvent::Snapshot { batch, data: snap })
            .iter()
            .all(|ev| super::super::fits_frame(encode_json(ev).unwrap().len()))
    );
}

#[test]
fn free_text_is_clipped_so_one_item_never_nears_the_frame_cap() {
    let huge = "\u{1F600}".repeat(100_000);
    let group =
        RemoteGroup::from(&Group { id: 1, name: huge, color: None, sort_order: 0, defaults: Default::default() });
    assert_eq!(group.name.chars().count(), MAX_REMOTE_TEXT);
    assert!(serde_json::to_vec(&group).unwrap().len() < PAGE_BYTES);
    assert_eq!(clip("short"), "short");
}
