use super::*;

#[test]
fn readonly_classification_blocks_all_mutations() {
    assert!(RemoteCommand::Ping.is_readonly());
    assert!(RemoteCommand::RequestSnapshot.is_readonly());
    assert!(RemoteCommand::SubscribePreviews { targets: vec![] }.is_readonly());
    assert!(RemoteCommand::PushUnsubscribe.is_readonly());
    assert!(
        RemoteCommand::PushSubscribe {
            endpoint: String::new(),
            p256dh: String::new(),
            auth: String::new(),
            vapid: String::new()
        }
        .is_readonly()
    );
    assert!(RemoteCommand::PreviewAck { instance_id: String::new(), seq: 0 }.is_readonly());
    assert!(RemoteCommand::TargetParse { input: "123".into() }.is_readonly());

    assert!(RemoteCommand::History { before: None, account_id: None, kind: None }.is_readonly());
    assert!(RemoteCommand::Playtime { account_id: None }.is_readonly());
    assert!(RemoteCommand::CrashDetail { id: 1 }.is_readonly());
    assert!(RemoteCommand::AccountSettings { account_id: 1 }.is_readonly());
    assert!(RemoteCommand::Screenshot { id: "a".into() }.is_readonly());

    assert!(!RemoteCommand::AccountSettingsSet { account_id: 1, patch: Default::default() }.is_readonly());
    assert!(RemoteCommand::ScheduleList.is_readonly());
    assert!(!RemoteCommand::ScheduleAdd { in_secs: 60, action: RemotePlanned::CloseAll }.is_readonly());
    assert!(!RemoteCommand::ScheduleCancel { id: Some(1) }.is_readonly());
    assert!(!RemoteCommand::RejoinCrashed.is_readonly());
    assert!(!RemoteCommand::InstancesCloseAll.is_readonly());
    assert!(!RemoteCommand::PanicKill { confirmed: true }.is_readonly());
    assert!(!RemoteCommand::ShutdownCancel.is_readonly());
    assert!(!RemoteCommand::InstanceClose { id: "a".into(), force: false }.is_readonly());
    assert!(!RemoteCommand::LaunchFavourite { favourite_id: 1, account_ids: vec![], fps_cap: None }.is_readonly());
    assert!(!RemoteCommand::InstanceRejoin { id: "a".into() }.is_readonly());
}

struct Pc;

impl Owners for Pc {
    fn client(&self, id: &str) -> Option<i64> {
        match id {
            "mine" => Some(1),
            "theirs" => Some(2),
            _ => None,
        }
    }

    fn batch(&self, id: &str) -> Vec<i64> {
        match id {
            "mine" => vec![1],
            "mixed" => vec![1, 2],
            "theirs" => vec![2],
            _ => Vec::new(),
        }
    }

    fn favourite(&self, id: i64) -> Option<Vec<i64>> {
        match id {
            1 => Some(vec![1]),
            2 => Some(vec![1, 2]),
            _ => None,
        }
    }

    fn crash(&self, id: i64) -> Option<i64> {
        self.favourite(id)?.last().copied()
    }

    fn planned(&self, id: i64) -> Option<Vec<i64>> {
        if id == NOBODYS_PLAN { Some(vec![]) } else { self.favourite(id) }
    }
}

const NOBODYS_PLAN: i64 = 3;

fn commands_of(account: i64, client: &str, batch: &str, favourite: i64) -> Vec<RemoteCommand> {
    let place = json!({ "kind": "place", "placeId": 1, "launchData": null });
    let limits = json!({ "cpuCap": null, "eco": false, "trimEveryMin": null, "affinity": null });
    let ops = [
        json!({ "op": "launch", "accountId": account, "target": place }),
        json!({ "op": "bulkLaunch", "request": { "accountIds": [1, account], "target": place, "delayMs": 0, "sameServer": "off", "fpsCap": null } }),
        json!({ "op": "launchFavourite", "favouriteId": 1, "accountIds": [account] }),
        json!({ "op": "launchFavourite", "favouriteId": favourite }),
        json!({ "op": "bulkCancel", "batchId": batch }),
        json!({ "op": "instanceClose", "id": client, "force": false }),
        json!({ "op": "instanceMove", "id": client, "target": place }),
        json!({ "op": "instanceRejoin", "id": client }),
        json!({ "op": "instanceSetAntiAfk", "id": client, "enabled": true }),
        json!({ "op": "instanceSetLimits", "id": client, "limits": limits }),
        json!({ "op": "instanceTrim", "id": client }),
        json!({ "op": "instanceShow", "id": client, "what": "focus" }),
        json!({ "op": "instanceMicro", "id": client, "on": true }),
        json!({ "op": "instanceStopRelaunch", "id": client }),
        json!({ "op": "inputTouch", "id": client, "touch": 1, "x": 0.5, "y": 0.5, "what": "down" }),
        json!({ "op": "inputCamera", "id": client, "x": 0.5, "y": 0.5, "what": "down" }),
        json!({ "op": "inputKey", "id": client, "code": "KeyW", "down": true }),
        json!({ "op": "history", "accountId": account, "kind": "crash", "before": 5 }),
        json!({ "op": "playtime", "accountId": account }),
        json!({ "op": "crashDetail", "id": favourite }),
        json!({ "op": "screenshot", "id": client }),
        json!({ "op": "scheduleAdd", "inSecs": 60, "action": { "kind": "favourite", "favouriteId": favourite } }),
        json!({ "op": "scheduleAdd", "inSecs": 60, "action": { "kind": "launch", "accountIds": [1, account], "target": place } }),
        json!({ "op": "scheduleCancel", "id": favourite }),
        json!({ "op": "accountSettings", "accountId": account }),
        json!({ "op": "accountSettingsSet", "accountId": account, "patch": { "antiAfk": false } }),
        json!({ "op": "webRtcSignal", "instanceId": client, "payload": null }),
    ];
    ops.into_iter().map(|op| serde_json::from_value(op).unwrap()).collect()
}

#[test]
fn a_limited_device_reaches_only_its_accounts_through_every_command() {
    let limited = Reach::Some { accounts: [1].into(), groups: [7].into() };
    for cmd in commands_of(1, "mine", "mine", 1) {
        assert_eq!(outside(&Pc, &limited, &cmd), None, "{cmd:?}");
    }
    for cmd in commands_of(2, "theirs", "mixed", 2).into_iter().chain(commands_of(99, "gone", "theirs", 9)) {
        assert!(outside(&Pc, &limited, &cmd).is_some(), "{cmd:?}");
        assert_eq!(outside(&Pc, &Reach::All, &cmd), None, "{cmd:?}");
    }
    let unseen = RemoteCommand::ScheduleCancel { id: Some(NOBODYS_PLAN) };
    assert_eq!(outside(&Pc, &limited, &unseen).map(|e| e.0), Some("not_found"));
    let whole_pc = [
        json!({ "op": "instancesCloseAll" }),
        json!({ "op": "instancesShowAll", "what": "minimize" }),
        json!({ "op": "instancesTile", "micro": false }),
        json!({ "op": "instancesRetryRelaunch" }),
        json!({ "op": "panicKill", "confirmed": true }),
        json!({ "op": "shutdownSchedule", "inSecs": 60, "closeClients": true }),
        json!({ "op": "shutdownCancel" }),
        json!({ "op": "scheduleAdd", "inSecs": 60, "action": { "kind": "closeAll" } }),
        json!({ "op": "scheduleCancel" }),
        json!({ "op": "accountSettingsSet", "accountId": 1, "patch": { "main": true } }),
    ];
    for op in whole_pc {
        let cmd: RemoteCommand = serde_json::from_value(op).unwrap();
        assert_eq!(outside(&Pc, &limited, &cmd).map(|e| e.0), Some("out_of_scope"), "{cmd:?}");
    }
}

#[test]
fn a_foreign_client_looks_the_same_as_a_missing_one() {
    let limited = Reach::Some { accounts: [1].into(), groups: [7].into() };
    let answer = |id: &str| outside(&Pc, &limited, &RemoteCommand::InstanceTrim { id: id.into() });
    assert_eq!(answer("theirs"), answer("gone"));
    let account = |account_id| {
        RemoteCommand::BulkLaunch {
            request: serde_json::from_value(json!({ "accountIds": [account_id], "target": { "kind": "place", "placeId": 1 }, "delayMs": 0, "sameServer": "off", "fpsCap": null })).unwrap(),
        }
    };
    assert_eq!(outside(&Pc, &limited, &account(2)), outside(&Pc, &limited, &account(99)));
}

#[test]
fn a_limited_device_sees_neither_other_accounts_nor_the_other_groups_of_its_own() {
    let limited = Reach::Some { accounts: [1].into(), groups: [7].into() };
    let account = |id, group_ids: &[i64]| AccountSummary {
        group_ids: group_ids.to_vec(),
        ..crate::remote::protocol::tests::account(id, "")
    };
    let accounts = [account(1, &[7, 8]), account(2, &[8])];
    let seen = visible_accounts(&accounts, &limited);
    assert_eq!(seen.iter().map(|a| (a.id, a.group_ids.clone())).collect::<Vec<_>>(), [(1, vec![7])]);
    assert_eq!(visible_accounts(&accounts, &Reach::All).len(), 2);
    let item = |account_id| crate::model::BulkItem {
        account_id,
        user_id: 9,
        stage: crate::model::BulkStage::Queued,
        instance_id: None,
    };
    let batch = |ids: &[i64]| BulkProgress {
        batch_id: "b".into(),
        target: crate::model::LaunchTarget::Place { place_id: 1, launch_data: None },
        same_server: SameServer::Off,
        delay_ms: 0,
        job_id: None,
        items: ids.iter().map(|&i| item(i)).collect(),
        stopped: None,
        done: false,
        note: None,
    };
    let [RemoteEvent::BulkProgress { progress, .. }] = &bulk_events(&batch(&[1, 2]), &limited)[..] else {
        panic!("one event")
    };
    assert_eq!(progress.items.iter().map(|i| i.account_id).collect::<Vec<_>>(), [1]);
    assert!(bulk_events(&batch(&[2]), &limited).is_empty(), "a batch without its accounts isn't mentioned");
}

#[test]
fn only_lifts_count_as_releases() {
    let key = |down| RemoteCommand::InputKey { id: "a".into(), code: "KeyW".into(), down, repeat: false };
    let touch = |what: &str| RemoteCommand::InputTouch { id: "a".into(), touch: 1, x: 0.5, y: 0.5, what: what.into() };
    let camera = |what: &str| RemoteCommand::InputCamera { id: "a".into(), x: 0.5, y: 0.5, what: what.into() };
    assert!(is_release(&key(false)) && is_release(&touch("up")) && is_release(&camera("up")));
    assert!(!is_release(&key(true)) && !is_release(&touch("down")) && !is_release(&camera("move")));
    assert!(!is_release(&RemoteCommand::InstancesCloseAll));
}

#[test]
fn a_lift_goes_through_for_a_client_the_tracker_no_longer_has() {
    let tracker = crate::instances::Tracker::new();
    assert_eq!(input_client(&tracker, "gone", true), Some(crate::instances::remote_input::Client::NONE));
    assert_eq!(input_client(&tracker, "gone", false), None);
}
