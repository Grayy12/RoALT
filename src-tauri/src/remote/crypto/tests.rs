use super::*;

#[test]
fn pc_id_matches_relay_rule() {
    assert_eq!(pc_id_for_secret_hash(&sha256_hex("pc-secret")).to_string(), "d5d6cc8b-7d41-ca38-749e-6786be4d1849");
    let id = PcIdentity::generate();
    assert_eq!(id.pc_id, pc_id_for_secret_hash(&id.pc_secret_hash_hex()));
}

#[test]
fn each_custom_relay_gets_its_own_secret_and_pc_id() {
    let id = PcIdentity::generate();
    let official = id.for_relay("wss://remote.roalt.dev/ws/remote", true).unwrap();
    assert_eq!((official.pc_id, official.pc_secret_hash_hex()), (id.pc_id, id.pc_secret_hash_hex()));
    let a = id.for_relay("wss://a.example/ws", false).unwrap();
    let b = id.for_relay("wss://b.example/ws", false).unwrap();
    assert_ne!(a.pc_secret_hash_hex(), id.pc_secret_hash_hex());
    assert_ne!(a.pc_secret_hash_hex(), b.pc_secret_hash_hex());
    assert_eq!(a.pc_id, pc_id_for_secret_hash(&a.pc_secret_hash_hex()));
    assert_eq!(a.pc_secret_hash_hex(), id.for_relay("wss://a.example/ws", false).unwrap().pc_secret_hash_hex());
    assert_eq!(a.public_key_bytes().unwrap(), id.public_key_bytes().unwrap());
}

#[test]
fn handshake_session_roundtrip_and_replay_rejection() {
    let pc = PcIdentity::generate();
    let viewer = PcIdentity::generate();
    let pc_id = pc.pc_id;
    let device_id = Uuid::new_v4();

    let pc_ephem = new_ephemeral_key();
    let viewer_ephem = new_ephemeral_key();

    let pc_hs = build_handshake(&pc.signing_key().unwrap(), &pc_ephem, DIR_PC_TO_VIEWER, pc_id, device_id);
    let viewer_hs = build_handshake(&viewer.signing_key().unwrap(), &viewer_ephem, DIR_VIEWER_TO_PC, pc_id, device_id);

    let pc_pub_from_hs =
        verify_handshake(&pc.public_key_bytes().unwrap(), &pc_hs, DIR_PC_TO_VIEWER, pc_id, device_id).unwrap();
    let viewer_pub_from_hs =
        verify_handshake(&viewer.public_key_bytes().unwrap(), &viewer_hs, DIR_VIEWER_TO_PC, pc_id, device_id).unwrap();

    assert!(verify_handshake(&viewer.public_key_bytes().unwrap(), &pc_hs, DIR_PC_TO_VIEWER, pc_id, device_id).is_err());
    assert!(verify_handshake(&pc.public_key_bytes().unwrap(), &pc_hs, DIR_VIEWER_TO_PC, pc_id, device_id).is_err());

    let mut pc_cipher =
        SessionCipher::derive(&pc_ephem, &viewer_pub_from_hs, &pc_pub_from_hs, &viewer_pub_from_hs, true).unwrap();
    let mut viewer_cipher =
        SessionCipher::derive(&viewer_ephem, &pc_pub_from_hs, &pc_pub_from_hs, &viewer_pub_from_hs, false).unwrap();

    let f1 = pc_cipher.seal(b"hello viewer").unwrap();
    assert_eq!(viewer_cipher.open(&f1).unwrap(), b"hello viewer");
    assert!(viewer_cipher.open(&f1).is_err());

    let mut f2 = pc_cipher.seal(b"second").unwrap();
    let last = f2.len() - 1;
    f2[last] ^= 0xFF;
    assert!(viewer_cipher.open(&f2).is_err());

    let r1 = viewer_cipher.seal(b"launch alts").unwrap();
    assert_eq!(pc_cipher.open(&r1).unwrap(), b"launch alts");
}

#[test]
fn qr_and_manual_pairing_crypto_match() {
    let pair_id = random_pair_id();
    let secret = random_bytes::<32>();
    let k = derive_qr_pair_key(&secret, &pair_id).unwrap();
    let blob = seal_pair_blob(&k, DIR_VIEWER_TO_PC, &pair_id, br#"{"deviceId":"abc"}"#).unwrap();
    assert_eq!(open_pair_blob(&k, DIR_VIEWER_TO_PC, &pair_id, &blob).unwrap(), br#"{"deviceId":"abc"}"#);
    assert!(open_pair_blob(&k, DIR_VIEWER_TO_PC, "wrong-id", &blob).is_err());
    assert!(open_pair_blob(&k, DIR_PC_TO_VIEWER, &pair_id, &blob).is_err(), "a join must not open as an ack");

    let pc_e = new_ephemeral_key();
    let br_e = new_ephemeral_key();
    let nonce = random_bytes::<32>();
    let th = pair_transcript(PAIR_MODE_MANUAL, &pair_id, &pubkey_bytes(&pc_e), &pubkey_bytes(&br_e), &nonce);
    let (k_pc, sas_pc) = derive_manual_pair_keys(&pc_e, &pubkey_bytes(&br_e), &th).unwrap();
    let (k_br, sas_br) = derive_manual_pair_keys(&br_e, &pubkey_bytes(&pc_e), &th).unwrap();
    assert_eq!(*k_pc, *k_br);
    assert_eq!(sas_pc, sas_br);
    assert_eq!(sas_pc.len(), 7);

    let other =
        pair_transcript(PAIR_MODE_MANUAL, &pair_id, &pubkey_bytes(&pc_e), &pubkey_bytes(&br_e), &random_bytes::<32>());
    assert_ne!(*derive_manual_pair_keys(&pc_e, &pubkey_bytes(&br_e), &other).unwrap().0, *k_pc);
    assert_ne!(pair_transcript(PAIR_MODE_QR, &pair_id, &[], &[], &nonce), th);
}

#[test]
fn pairing_bindings_verify_only_their_transcript() {
    let pc = PcIdentity::generate();
    let device = SigningKey::from_slice(&[0x66u8; 32]).unwrap();
    let device_pub = device.verifying_key().to_encoded_point(false).as_bytes().to_vec();
    let device_id = Uuid::new_v4();
    let th = pair_transcript(PAIR_MODE_QR, "0123456789abcdef", &[], &[], &[7u8; 32]);
    let other = pair_transcript(PAIR_MODE_QR, "0123456789abcdef", &[], &[], &[8u8; 32]);

    let sig: Signature = device.sign(&device_bind_message(&th, device_id, &device_pub));
    assert!(verify_device_binding(&device_pub, &th, device_id, &sig.to_bytes()).is_ok());
    assert!(verify_device_binding(&device_pub, &other, device_id, &sig.to_bytes()).is_err());
    assert!(verify_device_binding(&device_pub, &th, Uuid::new_v4(), &sig.to_bytes()).is_err());
    assert!(verify_device_binding(&pc.public_key_bytes().unwrap(), &th, device_id, &sig.to_bytes()).is_err());

    let pc_sig = sign_pc_binding(&pc.signing_key().unwrap(), &th, pc.pc_id, device_id);
    let vk = VerifyingKey::from_sec1_bytes(&pc.public_key_bytes().unwrap()).unwrap();
    let msg = pc_bind_message(&th, pc.pc_id, &pc.public_key_bytes().unwrap(), device_id);
    assert!(vk.verify(&msg, &Signature::from_slice(&pc_sig).unwrap()).is_ok());
}

#[test]
fn manual_code_format() {
    let code = random_manual_code();
    assert_eq!(code.len(), 9);
    assert_eq!(code.as_bytes()[4], b'-');
}

const INTEROP_PC_STATIC_PUB: &str =
    "BAIX5hfwtkQ5KCePlpmeaaI6TywVK99tbN9m5bgCgtTtGUp968uXcS0t2jyoWqh2Wlb0X8dYWZZS8ol8ZTBuV5Q";
const INTEROP_PC_HS: &str = "AQTWWpOXfKo9GwgYUv9Xp55GXxZgV3MEuurVBd06SFic81AYXolTct9iIeo6E3VX5HP922dV8FvVB8PFM_zpyRKFh0WGmYWxHxuvWsRuSPySACGb2ySSuApgzYbOyrZGRdpz00GFgdJ9mL1I6jwQv3Bn9-cPw7Ne4_CSbXkqu0byTg";
const INTEROP_VIEWER_EPHEM_PUB: &str =
    "BFGnWAgziY6hsYPL1zUKQJkHjG7xweGOlwzXaDA18l59ARBSJxKwtafP8IFoVIaYSpTmgx7axG5zYPqdg0p6gaE";
const INTEROP_FRAME: &str = "AgAAAAAAAAABGz9lADf3exgLBceQ8mcZIQplYmM_OlVj3SLHXgD2QA";
const INTEROP_QR_BLOB: &str = "JtM7ujKBI809qllUdXgVYlyGrSBpY-Ik3XLmuNgACXTl";
const INTEROP_MANUAL_BLOB: &str = "nxrFIADmScVoH9RN6lyVp6uh0YdEFM3n22DC05R5Yta2xxVc_A";
const INTEROP_PC_BIND_SIG: &str =
    "lgHJXVPUMByxy8ADSyM9a0J4dJPNY4ql_oeg7HjMppZliQ-9qae_rc-O9z1uSYWjyi-GzLYEGPe3WStjqTXMSg";
const INTEROP_COMMIT: &str = "e179054dbf57cebe74ee5be8ed103a7f47072eedb5e3e036475be4ba0d6c998f";
const INTEROP_QR_TRANSCRIPT: &str = "76d48323f8391c641079a1d56f6113e1de94ccd31ae6b2c1042a5f5b52478513";
const INTEROP_MANUAL_TRANSCRIPT: &str = "579f983dd0316b473126e5622174c23bb57919fdee3a740b863c8949ad8cc281";
const INTEROP_SAS: &str = "788 711";
const WEB_DEVICE_PUB: &str = "BBec6s4dd5vbaoX71zsuDENxCZE5RZPn8rRA4ZYmjlwTS2nbg9daAIOyTgO-9o6ZjZ8sbxk0BgUz0nLr0MlhKrw";
const WEB_DEVICE_SIG: &str = "p28FIx4nF0_p4xyPOY1e2S5TdogJQLnpmKMU4B0itVOYcOeJ1McD5GBBcSBUIc8wq42bS_rIXx749FMe83CMnA";
const WEB_MANUAL_BLOB: &str = "XDlLyVJvYt_mSIR6B6r8X31Lsj5CFq9lcZco-4oydVhuQg";

#[test]
fn deterministic_webcrypto_interop_vector() {
    let pc_static_sk = SigningKey::from_slice(&[0x11u8; 32]).unwrap();
    let pc_ephem = SecretKey::from_slice(&[0x22u8; 32]).unwrap();
    let viewer_ephem = SecretKey::from_slice(&[0x33u8; 32]).unwrap();
    let pc_id = Uuid::parse_str("11111111-2222-4333-8444-555555555555").unwrap();
    let device_id = Uuid::parse_str("aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee").unwrap();

    let b64 = |bytes: &[u8]| URL_SAFE_NO_PAD.encode(bytes);
    let pc_static_pub = pc_static_sk.verifying_key().to_encoded_point(false).as_bytes().to_vec();
    assert_eq!(b64(&pc_static_pub), INTEROP_PC_STATIC_PUB);
    let pc_hs = build_handshake(&pc_static_sk, &pc_ephem, DIR_PC_TO_VIEWER, pc_id, device_id);
    assert_eq!(b64(&pc_hs), INTEROP_PC_HS);
    let pc_ephem_pub = pubkey_bytes(&pc_ephem);
    let viewer_ephem_pub = pubkey_bytes(&viewer_ephem);
    assert_eq!(b64(&viewer_ephem_pub), INTEROP_VIEWER_EPHEM_PUB);

    let mut pc_cipher =
        SessionCipher::derive(&pc_ephem, &viewer_ephem_pub, &pc_ephem_pub, &viewer_ephem_pub, true).unwrap();
    assert_eq!(b64(&pc_cipher.seal(b"hello from rust").unwrap()), INTEROP_FRAME);

    let pair_id = "0123456789abcdef";
    let nonce = [0x55u8; 32];
    assert_eq!(hex::encode(pair_commit(&viewer_ephem_pub, &nonce)), INTEROP_COMMIT);
    let qr_th = pair_transcript(PAIR_MODE_QR, pair_id, &[], &[], &nonce);
    assert_eq!(hex::encode(qr_th), INTEROP_QR_TRANSCRIPT);
    let manual_th = pair_transcript(PAIR_MODE_MANUAL, pair_id, &pc_ephem_pub, &viewer_ephem_pub, &nonce);
    assert_eq!(hex::encode(manual_th), INTEROP_MANUAL_TRANSCRIPT);
    let (manual_key, sas) = derive_manual_pair_keys(&pc_ephem, &viewer_ephem_pub, &manual_th).unwrap();
    assert_eq!(sas, INTEROP_SAS);
    assert_eq!(open_pair_blob(&manual_key, DIR_PC_TO_VIEWER, pair_id, INTEROP_MANUAL_BLOB).unwrap(), b"manual-ok");
    let qr_key = derive_qr_pair_key(&[0x44u8; 32], pair_id).unwrap();
    assert_eq!(open_pair_blob(&qr_key, DIR_PC_TO_VIEWER, pair_id, INTEROP_QR_BLOB).unwrap(), b"qr-ok");
    assert_eq!(b64(&sign_pc_binding(&pc_static_sk, &manual_th, pc_id, device_id)), INTEROP_PC_BIND_SIG);

    let web_device_pub = URL_SAFE_NO_PAD.decode(WEB_DEVICE_PUB).unwrap();
    let web_device_sig = URL_SAFE_NO_PAD.decode(WEB_DEVICE_SIG).unwrap();
    assert!(verify_device_binding(&web_device_pub, &manual_th, device_id, &web_device_sig).is_ok());
    let web_join = open_pair_blob(&manual_key, DIR_VIEWER_TO_PC, pair_id, WEB_MANUAL_BLOB).unwrap();
    assert_eq!(web_join, b"web-ok");
}
