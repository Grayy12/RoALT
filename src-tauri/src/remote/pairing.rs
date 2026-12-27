use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use uuid::Uuid;
use zeroize::Zeroizing;

use super::devices::check_scope;
use super::{
    ActivePairing, ApprovedPair, ControlSignal, PairStage, PendingPair, Remote, effective_pc_name, emit_changed,
    is_official_relay, is_paused, load_or_create_identity, relay_identity, validate_relay_url,
};
use crate::App;
use crate::commands::now_ms;
use crate::error::{AppError, Result};
use crate::model::{RemotePairSession, RemoteRole};
use crate::remote::crypto::{
    DIR_PC_TO_VIEWER, DIR_VIEWER_TO_PC, PAIR_MODE_MANUAL, PAIR_MODE_QR, PcIdentity, derive_manual_pair_keys,
    derive_qr_pair_key, new_ephemeral_key, open_pair_blob, pair_commit, pair_transcript, parse_pubkey, pubkey_bytes,
    random_manual_code, random_pair_id, random_token, seal_pair_blob, sign_pc_binding, verify_device_binding,
};
use crate::remote::scope::Scope;
use crate::storage::RemoteDeviceRow;
use crate::vault::master::random_bytes;

pub(super) const PAIR_DURATION_MS: i64 = 120_000;
pub(super) const PAIR_CONFIRM_MS: i64 = 60_000;
pub(super) const PENDING_DEVICE_MS: i64 = 10 * 60_000;
const MAX_PAIR_RENEWALS: u8 = 5;
pub(super) const WEB_BASE_URL: &str = "https://remote.roalt.dev/";

const MAX_DEVICES: usize = 64;
const TOO_MANY_DEVICES: &str =
    "64 devices are paired with this PC. Revoke one in Settings > Remote before pairing another.";

impl ActivePairing {
    pub(super) fn new(expires_at: i64) -> Self {
        let pair_id = random_pair_id();
        let qr_secret = Zeroizing::new(random_bytes::<32>());
        Self {
            pair_id,
            manual_code: random_manual_code(),
            qr_secret,
            expires_at,
            joiner: None,
            stage: PairStage::Open,
            renewals: 0,
        }
    }

    pub(super) fn strand(&mut self) -> bool {
        let joined = self.joiner.is_some() && !matches!(self.stage, PairStage::Aborted);
        if joined {
            self.stage = PairStage::Aborted;
        }
        joined
    }
}

pub(super) fn qr_url(relay_url: &str, pair_id: &str, qr_secret: &[u8; 32]) -> Option<String> {
    Some(format!("{}#pair={pair_id}.{}", dashboard_for(relay_url)?, URL_SAFE_NO_PAD.encode(qr_secret)))
}

pub(super) fn dashboard_for(relay_url: &str) -> Option<String> {
    if is_official_relay(relay_url) {
        return Some(WEB_BASE_URL.into());
    }
    let u = url::Url::parse(relay_url).ok().filter(|u| u.scheme() == "wss")?;
    let host = u.host_str()?;
    Some(match u.port() {
        Some(port) => format!("https://{host}:{port}/"),
        None => format!("https://{host}/"),
    })
}

impl Remote {
    pub(super) fn open_pairing(&self, pairing: ActivePairing) -> Result<Option<ActivePairing>> {
        let mut g = self.lock();
        if g.paused {
            return Err(paused_refusal());
        }
        Ok(g.pairing.replace(pairing))
    }
}

pub fn pair_start(app: &AppHandle) -> Result<RemotePairSession> {
    let s = app.state::<App>();
    if is_paused(app) {
        return Err(paused_refusal());
    }
    let settings = s.db.settings()?;
    if s.db.remote_devices()?.len() >= MAX_DEVICES {
        return Err(AppError::Invalid(TOO_MANY_DEVICES.into()));
    }
    let relay_url = validate_relay_url(&settings.remote.relay_url)?;
    let _ = load_or_create_identity(&s)?;
    if !settings.remote.enabled {
        let mut next = settings.remote.clone();
        next.enabled = true;
        let _ = crate::commands::settings::set_settings(
            app,
            &s,
            crate::model::SettingsPatch { remote: Some(next), ..Default::default() },
        )?;
    }

    let pairing = ActivePairing::new(now_ms() + PAIR_DURATION_MS);
    let session = RemotePairSession {
        pair_id: pairing.pair_id.clone(),
        qr_url: qr_url(&relay_url, &pairing.pair_id, &pairing.qr_secret),
        manual_code: pairing.manual_code.clone(),
        expires_at: pairing.expires_at,
        pending: None,
        aborted: false,
    };
    let (pair_id, manual_code) = (pairing.pair_id.clone(), pairing.manual_code.clone());
    if let Some(old) = s.remote.open_pairing(pairing)? {
        if let Some(joiner) = old.joiner {
            send_pair_mode(&s.remote, &old.pair_id, joiner, "denied");
        }
        s.remote.send_ctrl(ControlSignal::ClosePair { pair_id: old.pair_id });
    }
    s.remote.send_ctrl(ControlSignal::OpenPair { pair_id, manual_code });
    emit_changed(app);
    Ok(session)
}

fn paused_refusal() -> AppError {
    AppError::Invalid(tr!("Remote is paused. Resume it before pairing a device."))
}

pub fn pair_cancel(app: &AppHandle) {
    let s = app.state::<App>();
    let old = s.remote.lock().pairing.take();
    if let Some(p) = old {
        close_pairing(&s.remote, p, "closed");
        emit_changed(app);
    }
}

pub(super) fn close_pairing(remote: &Remote, p: ActivePairing, mode: &str) {
    if let Some(joiner) = p.joiner {
        send_pair_mode(remote, &p.pair_id, joiner, mode);
    }
    remote.send_ctrl(ControlSignal::ClosePair { pair_id: p.pair_id });
}

pub(super) fn pairing_open(p: &ActivePairing) -> bool {
    p.expires_at > now_ms() && !matches!(p.stage, PairStage::Aborted)
}

pub fn pair_approve(
    app: &AppHandle,
    viewer_id: &str,
    approve: bool,
    role: RemoteRole,
    groups: Option<Vec<i64>>,
    sas: Option<&str>,
) -> Result<()> {
    let s = app.state::<App>();
    let scope = Scope::of(groups);
    if approve {
        check_scope(&s, &Scope::All, &scope)?;
    }
    let target_vid = Uuid::parse_str(viewer_id).map_err(|_| AppError::NotFound)?;
    if approve && s.db.remote_devices()?.len() >= MAX_DEVICES {
        return Err(AppError::Invalid(TOO_MANY_DEVICES.into()));
    }
    let settings = s.db.settings()?;
    let identity = relay_identity(&s, &validate_relay_url(&settings.remote.relay_url)?)?;
    let pc_name = effective_pc_name(&settings.remote);
    let (pair_id, ack) = {
        let mut g = s.remote.lock();
        let Some(p) = g.pairing.as_mut().filter(|p| p.joiner == Some(target_vid) && p.expires_at > now_ms()) else {
            return Err(AppError::NotFound);
        };
        let PairStage::Pending(m) = &p.stage else {
            return Err(AppError::NotFound);
        };
        if m.sas.as_deref() != sas {
            return Err(AppError::Invalid("The pairing request changed. Check the code again.".into()));
        }
        let pair_id = p.pair_id.clone();
        if !approve {
            g.pairing = None;
            drop(g);
            send_pair_mode(&s.remote, &pair_id, target_vid, "denied");
            s.remote.send_ctrl(ControlSignal::ClosePair { pair_id });
            emit_changed(app);
            return Ok(());
        }
        let (ack, approved) = approval(&identity, &pc_name, &pair_id, m, role, scope)?;
        p.stage = PairStage::Approved(Box::new(approved));
        p.expires_at = confirm_deadline(p.expires_at, now_ms());
        (pair_id, ack)
    };
    s.remote.send_ctrl(ControlSignal::ExtendPair { pair_id: pair_id.clone() });
    s.remote.send_ctrl(ControlSignal::SendPairMsg { pair_id, viewer_id: target_vid, data: ack });
    emit_changed(app);
    Ok(())
}

pub(super) fn confirm_deadline(expires_at: i64, now: i64) -> i64 {
    expires_at.max(now + PAIR_CONFIRM_MS)
}

fn send_pair_json(remote: &Remote, pair_id: &str, viewer_id: Uuid, msg: &serde_json::Value) {
    let data = URL_SAFE_NO_PAD.encode(msg.to_string());
    remote.send_ctrl(ControlSignal::SendPairMsg { pair_id: pair_id.to_owned(), viewer_id, data });
}

pub(super) fn send_pair_mode(remote: &Remote, pair_id: &str, viewer_id: Uuid, mode: &str) {
    send_pair_json(remote, pair_id, viewer_id, &serde_json::json!({ "mode": mode }));
}

#[derive(Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub(super) enum PairJoinMsg {
    Qr { nonce_b64: String, blob: String },
    ManualCommit { commit_b64: String },
    ManualReveal { ephem_pub_b64: String, nonce_b64: String, blob: String },
    Done { blob: String },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeviceBinding {
    device_id: Uuid,
    device_pub_b64: String,
    label: String,
    sig_b64: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PairAckPayload {
    pc_id: Uuid,
    pc_name: String,
    pc_pub_b64: String,
    room_token: String,
    role: RemoteRole,
    sig_b64: String,
}

fn is_invisible_format(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{0600}'..='\u{0605}'
            | '\u{061C}'
            | '\u{06DD}'
            | '\u{070F}'
            | '\u{0890}'..='\u{0891}'
            | '\u{08E2}'
            | '\u{115F}'
            | '\u{1160}'
            | '\u{17B4}'
            | '\u{17B5}'
            | '\u{180B}'..='\u{180F}'
            | '\u{200B}'..='\u{200F}'
            | '\u{2028}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{2800}'
            | '\u{3164}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{FEFF}'
            | '\u{FFA0}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{110BD}'
            | '\u{110CD}'
            | '\u{13430}'..='\u{1343F}'
            | '\u{1BCA0}'..='\u{1BCA3}'
            | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0000}'..='\u{E0FFF}'
    )
}

fn is_combining(c: char) -> bool {
    static MARK: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"^\p{M}$").expect("a valid pattern"));
    MARK.is_match(c.encode_utf8(&mut [0; 4]))
}

pub(super) fn sanitize_label(raw: &str) -> String {
    let mut clean = String::new();
    let mut marks = 0;
    for c in raw.chars().filter(|c| !c.is_control() && !is_invisible_format(*c)) {
        if is_combining(c) {
            marks += 1;
            if marks > 1 || clean.is_empty() {
                continue;
            }
        } else {
            marks = 0;
        }
        if c.is_whitespace() {
            if !clean.is_empty() && !clean.ends_with(' ') {
                clean.push(' ');
            }
            continue;
        }
        clean.push(c);
    }
    let trimmed = clean.trim();
    if trimmed.is_empty() { "Remote browser".into() } else { trimmed.chars().take(64).collect() }
}

fn approval(
    identity: &PcIdentity,
    pc_name: &str,
    pair_id: &str,
    pending: &PendingPair,
    role: RemoteRole,
    scope: Scope,
) -> Result<(String, ApprovedPair)> {
    let room_token = random_token();
    let now = now_ms();
    let ack = PairAckPayload {
        pc_id: identity.pc_id,
        pc_name: pc_name.to_owned(),
        pc_pub_b64: URL_SAFE_NO_PAD.encode(identity.public_key_bytes()?),
        room_token: room_token.clone(),
        role,
        sig_b64: URL_SAFE_NO_PAD.encode(sign_pc_binding(
            &identity.signing_key()?,
            &pending.transcript,
            identity.pc_id,
            pending.device_id,
        )),
    };
    let ack_bytes = serde_json::to_vec(&ack).map_err(|_| AppError::Crypto)?;
    let sealed = seal_pair_blob(&pending.pair_key, DIR_PC_TO_VIEWER, pair_id, &ack_bytes)?;
    let wrapped = serde_json::json!({ "mode": "ack", "blob": sealed }).to_string();
    let row = RemoteDeviceRow {
        id: pending.device_id.to_string(),
        label: pending.label.clone(),
        pubkey: pending.device_pubkey.clone(),
        room_token,
        role,
        scope,
        created_at: now,
        last_seen_at: None,
    };
    let approved = ApprovedPair {
        row,
        pair_key: pending.pair_key.clone(),
        transcript: pending.transcript,
        sas: pending.sas.clone(),
    };
    Ok((URL_SAFE_NO_PAD.encode(wrapped.as_bytes()), approved))
}

#[derive(Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub(super) enum SealedDone {
    Done {
        #[serde(default)]
        replaces: Vec<Replaces>,
    },
}

pub(super) fn done_proof(approved: &ApprovedPair, pair_id: &str, blob: &str) -> Option<Vec<Replaces>> {
    let plain = open_pair_blob(&approved.pair_key, DIR_VIEWER_TO_PC, pair_id, blob).ok()?;
    let SealedDone::Done { replaces } = serde_json::from_slice(&plain).ok()?;
    Some(replaces)
}

pub(super) fn enrolled_msg(pair_key: &[u8; 32], pair_id: &str) -> Result<serde_json::Value> {
    let blob = seal_pair_blob(pair_key, DIR_PC_TO_VIEWER, pair_id, br#"{"mode":"enrolled"}"#)?;
    Ok(serde_json::json!({ "mode": "enrolled", "blob": blob }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Replaces {
    device_id: Uuid,
    sig_b64: String,
}

pub(super) fn proven_replacements(
    replaces: &[Replaces],
    new_id: &str,
    transcript: &[u8; 32],
    stored_pubkey: impl Fn(&str) -> Option<Vec<u8>>,
) -> Vec<String> {
    let mut proven: Vec<String> = Vec::new();
    for r in replaces {
        let id = r.device_id.to_string();
        let holds_key = || {
            stored_pubkey(&id).is_some_and(|pubkey| {
                URL_SAFE_NO_PAD
                    .decode(&r.sig_b64)
                    .is_ok_and(|sig| verify_device_binding(&pubkey, transcript, r.device_id, &sig).is_ok())
            })
        };
        if id != new_id && !proven.contains(&id) && holds_key() {
            proven.push(id);
        }
    }
    proven
}

fn enroll(app: &AppHandle, pair_id: &str, viewer_id: Uuid, approved: ApprovedPair, replaces: Vec<Replaces>) {
    let s = app.state::<App>();
    let row = approved.row;
    let replaced = proven_replacements(&replaces, &row.id, &approved.transcript, |id| {
        s.db.remote_device(id).ok().flatten().map(|old| old.pubkey)
    });
    let saved = enrolled_msg(&approved.pair_key, pair_id).and_then(|msg| {
        s.db.remote_device_insert(&row, PENDING_DEVICE_MS, &replaced)?;
        crate::vault::throttle::record(&s.db, crate::model::SecurityEventKind::DeviceApproved, None, Some(&row.label));
        Ok(msg)
    });
    let msg = match saved {
        Ok(msg) => msg,
        Err(e) => {
            log::warn!("remote: could not save the paired device: {e}");
            send_pair_mode(&s.remote, pair_id, viewer_id, "denied");
            s.remote.send_ctrl(ControlSignal::ClosePair { pair_id: pair_id.to_owned() });
            emit_changed(app);
            return;
        }
    };
    s.remote.send_ctrl(ControlSignal::SyncTokens);
    send_pair_json(&s.remote, pair_id, viewer_id, &msg);
    s.remote.send_ctrl(ControlSignal::ClosePair { pair_id: pair_id.to_owned() });
    log::info!("remote: paired new device {:?} ({}), waiting for its first connection", row.label, row.id);
    emit_changed(app);
}

pub(super) fn strand_joined_pairing(app: &AppHandle) {
    let s = app.state::<App>();
    let stranded = s.remote.lock().pairing.as_mut().is_some_and(ActivePairing::strand);
    if stranded {
        log::info!("remote: the relay connection dropped during a pairing; pairing stopped");
        emit_changed(app);
    }
}

pub(super) fn renew_taken_pairing(app: &AppHandle, taken_pair_id: &str) -> Option<(String, String)> {
    let s = app.state::<App>();
    let renewed = {
        let mut g = s.remote.lock();
        let p = g.pairing.as_mut().filter(|p| p.pair_id == taken_pair_id)?;
        if p.joiner.is_none() && p.renewals < MAX_PAIR_RENEWALS {
            let renewals = p.renewals + 1;
            *p = ActivePairing { renewals, ..ActivePairing::new(p.expires_at) };
            Some((p.pair_id.clone(), p.manual_code.clone()))
        } else {
            p.stage = PairStage::Aborted;
            None
        }
    };
    match &renewed {
        Some(_) => log::info!("remote: pairing code already taken on the relay; opened a fresh one"),
        None => log::warn!("remote: pairing code taken on the relay again; pairing stopped"),
    }
    emit_changed(app);
    renewed
}

pub(super) fn handle_pair_join(app: &AppHandle, pair_id: &str, viewer_id: Uuid, data_b64: &str) {
    let s = app.state::<App>();
    let msg = URL_SAFE_NO_PAD.decode(data_b64).ok().and_then(|raw| serde_json::from_slice::<PairJoinMsg>(&raw).ok());
    let late = {
        let mut g = s.remote.lock();
        let late = g.pairing.as_ref().is_some_and(|p| p.pair_id == pair_id && p.expires_at <= now_ms());
        late.then(|| g.pairing.take()).flatten()
    };
    if let Some(p) = late {
        if p.joiner != Some(viewer_id) {
            send_pair_mode(&s.remote, pair_id, viewer_id, "expired");
        }
        close_pairing(&s.remote, p, "expired");
        emit_changed(app);
        return;
    }
    let (first, aborted, challenge) = {
        let mut g = s.remote.lock();
        let Some(p) = g.pairing.as_mut().filter(|p| p.pair_id == pair_id && p.expires_at > now_ms()) else { return };
        if matches!(p.stage, PairStage::Aborted) {
            return;
        }
        let first = *p.joiner.get_or_insert(viewer_id);
        let done = match (&msg, &p.stage) {
            (Some(PairJoinMsg::Done { blob }), PairStage::Approved(a)) if first == viewer_id => {
                done_proof(a, pair_id, blob)
            }
            _ => None,
        };
        if let Some(replaces) = done {
            let taken = g.pairing.take();
            drop(g);
            if let Some(ActivePairing { stage: PairStage::Approved(approved), .. }) = taken {
                enroll(app, pair_id, viewer_id, *approved, replaces);
            }
            return;
        }
        let stage = std::mem::replace(&mut p.stage, PairStage::Aborted);
        if first == viewer_id
            && let Some(next) = msg.and_then(|m| next_pair_stage(stage, pair_id, &p.qr_secret, m))
        {
            p.stage = next;
        }
        let challenge = match &p.stage {
            PairStage::Committed { pc_ephem, .. } => Some(pubkey_bytes(pc_ephem)),
            _ => None,
        };
        (first, matches!(p.stage, PairStage::Aborted), challenge)
    };

    if aborted {
        log::warn!("remote: pairing stopped: a second device or an invalid request used the pairing code");
        send_pair_mode(&s.remote, pair_id, first, "aborted");
        if viewer_id != first {
            send_pair_mode(&s.remote, pair_id, viewer_id, "aborted");
        }
        s.remote.send_ctrl(ControlSignal::ClosePair { pair_id: pair_id.to_owned() });
    } else if let Some(pc_ephem_pub) = challenge {
        let msg = serde_json::json!({ "mode": "manual_challenge", "pairId": pair_id, "pcEphemPubB64": URL_SAFE_NO_PAD.encode(pc_ephem_pub) });
        s.remote.send_ctrl(ControlSignal::SendPairMsg {
            pair_id: pair_id.to_owned(),
            viewer_id,
            data: URL_SAFE_NO_PAD.encode(msg.to_string()),
        });
    }
    emit_changed(app);
}

pub(super) fn handle_pair_left(app: &AppHandle, pair_id: &str, viewer_id: Uuid) {
    let s = app.state::<App>();
    let ended = {
        let mut g = s.remote.lock();
        let ours = g.pairing.as_ref().is_some_and(|p| {
            p.pair_id == pair_id && p.joiner == Some(viewer_id) && !matches!(p.stage, PairStage::Aborted)
        });
        if ours {
            g.pairing = None;
        }
        ours
    };
    if ended {
        log::info!("remote: the pairing device left before pairing finished");
        s.remote.send_ctrl(ControlSignal::ClosePair { pair_id: pair_id.to_owned() });
        let _ = app.emit("remote://pairing", serde_json::json!({ "outcome": "left" }));
        emit_changed(app);
    }
}

pub(super) fn next_pair_stage(
    stage: PairStage,
    pair_id: &str,
    qr_secret: &[u8; 32],
    msg: PairJoinMsg,
) -> Option<PairStage> {
    match (stage, msg) {
        (PairStage::Open, PairJoinMsg::Qr { nonce_b64, blob }) => {
            let transcript = pair_transcript(PAIR_MODE_QR, pair_id, &[], &[], &decode_array(&nonce_b64)?);
            let key = derive_qr_pair_key(qr_secret, pair_id).ok()?;
            open_device_binding(key, None, pair_id, &blob, transcript)
        }
        (PairStage::Open, PairJoinMsg::ManualCommit { commit_b64 }) => {
            Some(PairStage::Committed { commit: decode_array(&commit_b64)?, pc_ephem: new_ephemeral_key() })
        }
        (PairStage::Committed { commit, pc_ephem }, PairJoinMsg::ManualReveal { ephem_pub_b64, nonce_b64, blob }) => {
            let br_ephem = decode_array::<65>(&ephem_pub_b64)?;
            let nonce = decode_array::<32>(&nonce_b64)?;
            if pair_commit(&br_ephem, &nonce) != commit {
                return None;
            }
            let transcript = pair_transcript(PAIR_MODE_MANUAL, pair_id, &pubkey_bytes(&pc_ephem), &br_ephem, &nonce);
            let (key, sas) = derive_manual_pair_keys(&pc_ephem, &br_ephem, &transcript).ok()?;
            open_device_binding(key, Some(sas), pair_id, &blob, transcript)
        }
        _ => None,
    }
}

fn decode_array<const N: usize>(b64: &str) -> Option<[u8; N]> {
    URL_SAFE_NO_PAD.decode(b64).ok()?.try_into().ok()
}

fn open_device_binding(
    pair_key: Zeroizing<[u8; 32]>,
    sas: Option<String>,
    pair_id: &str,
    blob: &str,
    transcript: [u8; 32],
) -> Option<PairStage> {
    let plain = open_pair_blob(&pair_key, DIR_VIEWER_TO_PC, pair_id, blob).ok()?;
    let binding: DeviceBinding = serde_json::from_slice(&plain).ok()?;
    let device_pubkey = URL_SAFE_NO_PAD.decode(&binding.device_pub_b64).ok()?;
    parse_pubkey(&device_pubkey).ok()?;
    let sig = URL_SAFE_NO_PAD.decode(&binding.sig_b64).ok()?;
    verify_device_binding(&device_pubkey, &transcript, binding.device_id, &sig).ok()?;
    Some(PairStage::Pending(PendingPair {
        device_id: binding.device_id,
        label: sanitize_label(&binding.label),
        device_pubkey,
        pair_key,
        sas,
        transcript,
    }))
}
