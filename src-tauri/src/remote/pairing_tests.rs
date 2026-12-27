use p256::ecdsa::SigningKey;

use super::crypto::sign_device_binding;
use super::devices::scope_change_allowed;
use super::pairing::{
    PAIR_CONFIRM_MS, PAIR_DURATION_MS, PairJoinMsg, SealedDone, WEB_BASE_URL, confirm_deadline, dashboard_for,
    done_proof, enrolled_msg, next_pair_stage, proven_replacements, qr_url,
};
use super::viewers::needs_plus;
use super::*;
use crate::model::RemoteTier;
use crate::remote::crypto::{
    DIR_PC_TO_VIEWER, DIR_VIEWER_TO_PC, PAIR_MODE_MANUAL, PAIR_MODE_QR, derive_manual_pair_keys, derive_qr_pair_key,
    new_ephemeral_key, open_pair_blob, pair_commit, pair_transcript, pubkey_bytes, random_token, seal_pair_blob,
};
use crate::remote::protocol::RemoteCommand;
use crate::vault::master::random_bytes;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

const PAIR_ID: &str = "0123456789abcdef";

fn binding_blob(key: &[u8; 32], dir: u8, transcript: &[u8; 32], device: &SigningKey, device_id: Uuid) -> String {
    let device_pub = device.verifying_key().to_encoded_point(false).as_bytes().to_vec();
    let sig = sign_device_binding(device, transcript, device_id, &device_pub);
    let json = serde_json::json!({
        "deviceId": device_id,
        "devicePubB64": URL_SAFE_NO_PAD.encode(&device_pub),
        "label": "Phone\u{202E}\u{200B}lanigiro",
        "sigB64": URL_SAFE_NO_PAD.encode(sig),
    });
    seal_pair_blob(key, dir, PAIR_ID, json.to_string().as_bytes()).unwrap()
}

fn parse(json: serde_json::Value) -> PairJoinMsg {
    serde_json::from_value(json).unwrap()
}

#[test]
fn new_input_and_the_paid_features_need_plus() {
    let key = |down| RemoteCommand::InputKey { id: "a".into(), code: "KeyW".into(), down, repeat: false };
    let touch = |what: &str| RemoteCommand::InputTouch { id: "a".into(), touch: 1, x: 0.5, y: 0.5, what: what.into() };
    let plan = |tier| Some(RemotePlan { tier, until: None });
    let paid = [
        RemoteCommand::History { before: None, account_id: None, kind: None },
        RemoteCommand::Playtime { account_id: None },
        RemoteCommand::CrashDetail { id: 1 },
        RemoteCommand::AccountSettings { account_id: 1 },
        RemoteCommand::AccountSettingsSet { account_id: 1, patch: Default::default() },
        RemoteCommand::RejoinCrashed,
        RemoteCommand::Screenshot { id: "a".into() },
        RemoteCommand::ScheduleAdd { in_secs: 60, action: schedule::RemotePlanned::CloseAll },
    ];
    for cmd in [key(true), touch("down"), touch("move")].into_iter().chain(paid) {
        assert!(needs_plus(&cmd, plan(RemoteTier::Free)));
        assert!([None, plan(RemoteTier::Grace), plan(RemoteTier::Plus)].into_iter().all(|p| !needs_plus(&cmd, p)));
    }
    for cmd in [
        key(false),
        touch("up"),
        RemoteCommand::ScheduleList,
        RemoteCommand::ScheduleCancel { id: None },
        RemoteCommand::InstancesCloseAll,
        RemoteCommand::RequestSnapshot,
    ] {
        assert!(!needs_plus(&cmd, plan(RemoteTier::Free)));
    }
}

#[test]
fn without_plus_a_limit_can_only_get_tighter() {
    let plan = |tier| Some(RemotePlan { tier, until: None });
    let groups = |g: &[i64]| Scope::of(Some(g.to_vec()));
    let free = |before: &Scope, next: &Scope| scope_change_allowed(plan(RemoteTier::Free), before, next);
    assert!(free(&groups(&[1, 2]), &groups(&[1])) && free(&Scope::All, &Scope::All));
    assert!(
        !free(&groups(&[1]), &groups(&[1, 2]))
            && !free(&groups(&[1]), &Scope::All)
            && !free(&Scope::All, &groups(&[1]))
    );
    for tier in [None, plan(RemoteTier::Grace), plan(RemoteTier::Plus)] {
        assert!(
            scope_change_allowed(tier, &groups(&[1]), &Scope::All)
                && scope_change_allowed(tier, &Scope::All, &groups(&[1]))
        );
    }
}

#[test]
fn a_late_approval_leaves_the_device_time_to_confirm() {
    let opened = 1_000_000;
    let expires = opened + PAIR_DURATION_MS;
    let approved = opened + 100_000;
    let deadline = confirm_deadline(expires, approved);
    assert_eq!(deadline, approved + PAIR_CONFIRM_MS);
    assert!(deadline > expires + 30_000, "a done 30 s after the first window still enrolls");
    assert_eq!(confirm_deadline(expires, opened + 10_000), expires, "an early approval keeps its window");
}

#[test]
fn a_re_pairing_drops_every_old_device_whose_key_it_proves() {
    let transcript = [9u8; 32];
    let devices = [0x31u8, 0x32, 0x33].map(|b| (Uuid::from_bytes([b; 16]), SigningKey::from_slice(&[b; 32]).unwrap()));
    let pubkey = |key: &SigningKey| key.verifying_key().to_encoded_point(false).as_bytes().to_vec();
    let proof = |id: Uuid, key: &SigningKey| serde_json::json!({ "deviceId": id, "sigB64": URL_SAFE_NO_PAD.encode(sign_device_binding(key, &transcript, id, &pubkey(key))) });
    let [(a, ka), (b, kb), (c, kc)] = &devices;
    let wrong_key = serde_json::json!({ "deviceId": c, "sigB64": proof(*a, ka)["sigB64"] });
    let done = serde_json::json!({ "mode": "done", "replaces": [proof(*a, ka), proof(*b, kb), proof(*a, ka), wrong_key, proof(*c, kc)] });
    let SealedDone::Done { replaces } = serde_json::from_value(done).unwrap();
    let stored = |id: &str| devices.iter().find(|(d, _)| d.to_string() == id).map(|(_, k)| pubkey(k));
    assert_eq!(proven_replacements(&replaces, &c.to_string(), &transcript, stored), [a.to_string(), b.to_string()]);
}

#[test]
fn manual_pairing_needs_matching_commit_and_signed_identity() {
    let device = SigningKey::from_slice(&[0x66u8; 32]).unwrap();
    let device_id = Uuid::new_v4();
    let br_ephem = new_ephemeral_key();
    let br_pub = pubkey_bytes(&br_ephem);
    let nonce = random_bytes::<32>();
    let commit = parse(
        serde_json::json!({ "mode": "manual_commit", "commitB64": URL_SAFE_NO_PAD.encode(pair_commit(&br_pub, &nonce)) }),
    );

    let Some(PairStage::Committed { commit, pc_ephem }) = next_pair_stage(PairStage::Open, PAIR_ID, &[0; 32], commit)
    else {
        panic!("a commitment must get the PC's ephemeral key")
    };
    let pc_pub = pubkey_bytes(&pc_ephem);
    let transcript = pair_transcript(PAIR_MODE_MANUAL, PAIR_ID, &pc_pub, &br_pub, &nonce);
    let (key, sas) = derive_manual_pair_keys(&br_ephem, &pc_pub, &transcript).unwrap();
    let reveal = |nonce: [u8; 32], dir: u8| {
        parse(serde_json::json!({
            "mode": "manual_reveal",
            "ephemPubB64": URL_SAFE_NO_PAD.encode(br_pub),
            "nonceB64": URL_SAFE_NO_PAD.encode(nonce),
            "blob": binding_blob(&key, dir, &transcript, &device, device_id),
        }))
    };
    let committed = || PairStage::Committed { commit, pc_ephem: pc_ephem.clone() };

    assert!(next_pair_stage(committed(), PAIR_ID, &[0; 32], reveal(random_bytes::<32>(), DIR_VIEWER_TO_PC)).is_none());
    assert!(next_pair_stage(committed(), PAIR_ID, &[0; 32], reveal(nonce, DIR_PC_TO_VIEWER)).is_none());
    let Some(PairStage::Pending(p)) = next_pair_stage(committed(), PAIR_ID, &[0; 32], reveal(nonce, DIR_VIEWER_TO_PC))
    else {
        panic!("a valid reveal must wait for approval")
    };
    assert_eq!(p.sas.as_deref(), Some(sas.as_str()));
    assert_eq!(p.device_id, device_id);
    assert_eq!(p.label, "Phonelanigiro");
    assert_eq!(p.device_pubkey, device.verifying_key().to_encoded_point(false).as_bytes());
}

#[test]
fn only_a_sealed_done_for_this_pairing_enrolls() {
    let key = random_bytes::<32>();
    let row = RemoteDeviceRow {
        id: Uuid::new_v4().to_string(),
        label: "Phone".into(),
        pubkey: Vec::new(),
        room_token: random_token(),
        role: RemoteRole::Readonly,
        scope: Scope::All,
        created_at: 0,
        last_seen_at: None,
    };
    let approved = ApprovedPair { row, pair_key: Zeroizing::new(key), transcript: [0; 32], sas: None };
    let seal =
        |dir: u8, json: serde_json::Value| seal_pair_blob(&key, dir, PAIR_ID, json.to_string().as_bytes()).unwrap();

    assert!(
        done_proof(&approved, PAIR_ID, &seal(DIR_VIEWER_TO_PC, serde_json::json!({ "mode": "done" })))
            .is_some_and(|r| r.is_empty())
    );
    let device = SigningKey::from_slice(&[0x55u8; 32]).unwrap();
    let binding = binding_blob(&key, DIR_VIEWER_TO_PC, &[0; 32], &device, Uuid::new_v4());
    assert!(done_proof(&approved, PAIR_ID, &binding).is_none(), "the device binding must not stand in for done");
    assert!(done_proof(&approved, PAIR_ID, &seal(DIR_VIEWER_TO_PC, serde_json::json!({}))).is_none());
    assert!(done_proof(&approved, PAIR_ID, &seal(DIR_PC_TO_VIEWER, serde_json::json!({ "mode": "done" }))).is_none());
    assert!(done_proof(&approved, PAIR_ID, "").is_none());
}

#[test]
fn a_lost_relay_connection_stops_only_a_joined_pairing() {
    let mut p = ActivePairing::new(i64::MAX);
    assert!(!p.strand(), "nobody joined: it opens again on the next connection");
    assert!(matches!(p.stage, PairStage::Open));
    p.joiner = Some(Uuid::new_v4());
    assert!(p.strand());
    assert!(matches!(p.stage, PairStage::Aborted));
    assert!(!p.strand());
}

#[test]
fn the_qr_link_carries_only_the_pairing_in_its_fragment() {
    let secret = [7u8; 32];
    let official = RemoteSettings::default().relay_url;
    assert_eq!(
        qr_url(&official, PAIR_ID, &secret),
        Some(format!("{WEB_BASE_URL}#pair={PAIR_ID}.{}", URL_SAFE_NO_PAD.encode(secret)))
    );
}

#[test]
fn a_custom_relay_pairs_through_the_dashboard_on_its_own_host() {
    assert_eq!(dashboard_for("wss://relay.example/ws/remote").as_deref(), Some("https://relay.example/"));
    assert_eq!(dashboard_for("wss://relay.example:8443/x?y=1").as_deref(), Some("https://relay.example:8443/"));
    assert_eq!(dashboard_for("wss://[::1]:9000/ws").as_deref(), Some("https://[::1]:9000/"));
    assert_eq!(dashboard_for("ws://localhost:8788/ws/remote"), None);
}

const INTEROP_ENROLLED_BLOB: &str = "7A_-ncL568EkElXtV89LuIgN9NvikzBf5BaJNHNBemUXuhT_ka4CTkJx0VYJocs";

#[test]
fn enrolled_matches_the_dashboard_interop_vector() {
    let pc_ephem = SecretKey::from_slice(&[0x22u8; 32]).unwrap();
    let viewer_pub = pubkey_bytes(&SecretKey::from_slice(&[0x33u8; 32]).unwrap());
    let th = pair_transcript(PAIR_MODE_MANUAL, PAIR_ID, &pubkey_bytes(&pc_ephem), &viewer_pub, &[0x55u8; 32]);
    let (key, _) = derive_manual_pair_keys(&pc_ephem, &viewer_pub, &th).unwrap();
    let fresh = enrolled_msg(&key, PAIR_ID).unwrap();
    let open = |blob: &str| open_pair_blob(&key, DIR_PC_TO_VIEWER, PAIR_ID, blob).unwrap();
    assert_eq!(open(fresh["blob"].as_str().unwrap()), open(INTEROP_ENROLLED_BLOB));
}

#[test]
fn enrolled_is_sealed_for_the_browser_and_cancel_is_not_a_message() {
    let key = random_bytes::<32>();
    let msg = enrolled_msg(&key, PAIR_ID).unwrap();
    assert_eq!(msg["mode"], "enrolled");
    let blob = msg["blob"].as_str().unwrap();
    assert_eq!(open_pair_blob(&key, DIR_PC_TO_VIEWER, PAIR_ID, blob).unwrap(), br#"{"mode":"enrolled"}"#);
    assert!(open_pair_blob(&key, DIR_VIEWER_TO_PC, PAIR_ID, blob).is_err());
    assert!(serde_json::from_value::<PairJoinMsg>(serde_json::json!({ "mode": "cancel" })).is_err());
}

#[test]
fn qr_pairing_waits_for_approval_and_rejects_out_of_order_messages() {
    let device = SigningKey::from_slice(&[0x77u8; 32]).unwrap();
    let device_id = Uuid::new_v4();
    let secret = random_bytes::<32>();
    let nonce = random_bytes::<32>();
    let key = derive_qr_pair_key(&secret, PAIR_ID).unwrap();
    let transcript = pair_transcript(PAIR_MODE_QR, PAIR_ID, &[], &[], &nonce);
    let join = || {
        parse(serde_json::json!({
            "mode": "qr",
            "nonceB64": URL_SAFE_NO_PAD.encode(nonce),
            "blob": binding_blob(&key, DIR_VIEWER_TO_PC, &transcript, &device, device_id),
        }))
    };

    let Some(PairStage::Pending(p)) = next_pair_stage(PairStage::Open, PAIR_ID, &secret, join()) else {
        panic!("a QR join must wait for approval")
    };
    assert!(p.sas.is_none());
    assert!(next_pair_stage(PairStage::Open, PAIR_ID, &random_bytes::<32>(), join()).is_none());
    assert!(next_pair_stage(PairStage::Pending(p), PAIR_ID, &secret, join()).is_none());
    let reveal = parse(serde_json::json!({ "mode": "manual_reveal", "ephemPubB64": "", "nonceB64": "", "blob": "" }));
    assert!(next_pair_stage(PairStage::Open, PAIR_ID, &secret, reveal).is_none());
}
