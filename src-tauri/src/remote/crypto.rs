#[cfg(test)]
mod tests;

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hkdf::Hkdf;
use p256::ecdh::diffie_hellman;
use p256::ecdsa::signature::{Signer, Verifier};
use p256::ecdsa::{Signature, SigningKey, VerifyingKey};
use p256::elliptic_curve::sec1::ToEncodedPoint;
use p256::{PublicKey, SecretKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::error::{AppError, Result};
use crate::vault::master::random_bytes;

pub const FRAME_HANDSHAKE: u8 = 0x01;
pub const FRAME_DATA: u8 = 0x02;
pub const DIR_PC_TO_VIEWER: u8 = 0x01;
pub const DIR_VIEWER_TO_PC: u8 = 0x02;

const HANDSHAKE_DOMAIN: &[u8] = b"roalt-remote-v1-hs";
const SESSION_INFO: &[u8] = b"roalt-remote-v1-session";
const QR_PAIR_INFO: &[u8] = b"roalt-remote-v2-pair-qr";
const MANUAL_PAIR_INFO: &[u8] = b"roalt-remote-v2-manual";
const MANUAL_SAS_INFO: &[u8] = b"roalt-remote-v2-sas";
const PAIR_TRANSCRIPT_DOMAIN: &[u8] = b"roalt-remote-v2-pair";
const PAIR_COMMIT_DOMAIN: &[u8] = b"roalt-remote-v2-commit";
const PAIR_BLOB_DOMAIN: &[u8] = b"roalt-remote-v2-blob";
const DEVICE_BIND_DOMAIN: &[u8] = b"roalt-remote-v2-device";
const PC_BIND_DOMAIN: &[u8] = b"roalt-remote-v2-pc";
const RELAY_SECRET_SALT: &[u8] = b"roalt-remote-v2-relay-secret";

pub const PAIR_MODE_QR: u8 = 0x01;
pub const PAIR_MODE_MANUAL: u8 = 0x02;

const MANUAL_ALPHABET: &[u8; 31] = b"23456789ABCDEFGHJKMNPQRSTUVWXYZ";

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct PcIdentity {
    pub pc_id: Uuid,
    pub pc_secret: String,
    pub static_priv_b64: String,
}

impl PcIdentity {
    pub fn generate() -> Self {
        let mut priv_bytes = Zeroizing::new(random_bytes::<32>());
        let sk = loop {
            if let Ok(sk) = SecretKey::from_slice(&*priv_bytes) {
                break sk;
            }
            *priv_bytes = random_bytes::<32>();
        };
        let raw_priv = Zeroizing::new(sk.to_bytes());
        let pc_secret = URL_SAFE_NO_PAD.encode(random_bytes::<32>());
        Self {
            pc_id: pc_id_for_secret_hash(&sha256_hex(&pc_secret)),
            pc_secret,
            static_priv_b64: URL_SAFE_NO_PAD.encode(raw_priv.as_slice()),
        }
    }

    pub fn pc_secret_hash_hex(&self) -> String {
        sha256_hex(&self.pc_secret)
    }

    pub fn for_relay(&self, relay_url: &str, official: bool) -> Result<Self> {
        if official {
            return Ok(self.clone());
        }
        let hk = Hkdf::<Sha256>::new(Some(RELAY_SECRET_SALT), self.pc_secret.as_bytes());
        let mut okm = Zeroizing::new([0u8; 32]);
        hk.expand(relay_url.as_bytes(), okm.as_mut()).map_err(|_| AppError::Crypto)?;
        let pc_secret = URL_SAFE_NO_PAD.encode(okm.as_slice());
        Ok(Self {
            pc_id: pc_id_for_secret_hash(&sha256_hex(&pc_secret)),
            pc_secret,
            static_priv_b64: self.static_priv_b64.clone(),
        })
    }

    pub fn signing_key(&self) -> Result<SigningKey> {
        let raw = Zeroizing::new(URL_SAFE_NO_PAD.decode(&self.static_priv_b64).map_err(|_| AppError::Crypto)?);
        SigningKey::from_slice(&raw).map_err(|_| AppError::Crypto)
    }

    pub fn public_key_bytes(&self) -> Result<Vec<u8>> {
        let sk = self.signing_key()?;
        Ok(sk.verifying_key().to_encoded_point(false).as_bytes().to_vec())
    }
}

pub fn pc_id_for_secret_hash(secret_hash_hex: &str) -> Uuid {
    let d = Sha256::digest(secret_hash_hex.as_bytes());
    let mut b = [0u8; 16];
    b.copy_from_slice(&d[..16]);
    Uuid::from_bytes(b)
}

pub fn sha256_hex(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

pub fn random_token() -> String {
    URL_SAFE_NO_PAD.encode(random_bytes::<32>())
}

pub fn random_pair_id() -> String {
    hex::encode(random_bytes::<8>())
}

pub fn random_manual_code() -> String {
    let mut out = String::with_capacity(9);
    let mut count = 0;
    while count < 8 {
        let [b] = random_bytes::<1>();
        if b < 248 {
            if count == 4 {
                out.push('-');
            }
            out.push(MANUAL_ALPHABET[(b % 31) as usize] as char);
            count += 1;
        }
    }
    out
}

pub fn new_ephemeral_key() -> SecretKey {
    let mut raw = Zeroizing::new(random_bytes::<32>());
    loop {
        if let Ok(sk) = SecretKey::from_slice(&*raw) {
            return sk;
        }
        *raw = random_bytes::<32>();
    }
}

pub fn pubkey_bytes(sk: &SecretKey) -> [u8; 65] {
    let pt = sk.public_key().to_encoded_point(false);
    let mut out = [0u8; 65];
    out.copy_from_slice(pt.as_bytes());
    out
}

pub fn parse_pubkey(bytes: &[u8]) -> Result<PublicKey> {
    if bytes.len() != 65 || bytes[0] != 0x04 {
        return Err(AppError::Crypto);
    }
    PublicKey::from_sec1_bytes(bytes).map_err(|_| AppError::Crypto)
}

fn handshake_transcript(role: u8, pc_id: Uuid, device_id: Uuid, ephem_pub: &[u8; 65]) -> Vec<u8> {
    let mut msg = Vec::with_capacity(HANDSHAKE_DOMAIN.len() + 1 + 16 + 16 + 65);
    msg.extend_from_slice(HANDSHAKE_DOMAIN);
    msg.push(role);
    msg.extend_from_slice(pc_id.as_bytes());
    msg.extend_from_slice(device_id.as_bytes());
    msg.extend_from_slice(ephem_pub);
    msg
}

pub fn build_handshake(
    static_signing: &SigningKey,
    ephem_sk: &SecretKey,
    role: u8,
    pc_id: Uuid,
    device_id: Uuid,
) -> Vec<u8> {
    let ephem_pub = pubkey_bytes(ephem_sk);
    let transcript = handshake_transcript(role, pc_id, device_id, &ephem_pub);
    let sig: Signature = static_signing.sign(&transcript);
    let mut out = Vec::with_capacity(130);
    out.push(FRAME_HANDSHAKE);
    out.extend_from_slice(&ephem_pub);
    out.extend_from_slice(&sig.to_bytes());
    out
}

pub fn verify_handshake(
    peer_static_pub_bytes: &[u8],
    frame: &[u8],
    expected_peer_role: u8,
    pc_id: Uuid,
    device_id: Uuid,
) -> Result<[u8; 65]> {
    if frame.len() != 130 || frame[0] != FRAME_HANDSHAKE {
        return Err(AppError::Crypto);
    }
    let peer_vk = VerifyingKey::from_sec1_bytes(peer_static_pub_bytes).map_err(|_| AppError::Crypto)?;
    let mut ephem_pub = [0u8; 65];
    ephem_pub.copy_from_slice(&frame[1..66]);
    let _ = parse_pubkey(&ephem_pub)?;
    let sig = Signature::from_slice(&frame[66..130]).map_err(|_| AppError::Crypto)?;
    let transcript = handshake_transcript(expected_peer_role, pc_id, device_id, &ephem_pub);
    peer_vk.verify(&transcript, &sig).map_err(|_| AppError::Crypto)?;
    Ok(ephem_pub)
}

pub struct SessionCipher {
    tx_key: Zeroizing<[u8; 32]>,
    rx_key: Zeroizing<[u8; 32]>,
    tx_dir: u8,
    rx_dir: u8,
    tx_seq: u64,
    rx_seq_next: u64,
}

impl SessionCipher {
    pub fn derive(
        my_ephem_sk: &SecretKey,
        peer_ephem_pub: &[u8; 65],
        pc_ephem_pub: &[u8; 65],
        viewer_ephem_pub: &[u8; 65],
        is_pc: bool,
    ) -> Result<Self> {
        let peer_pk = parse_pubkey(peer_ephem_pub)?;
        let shared = diffie_hellman(my_ephem_sk.to_nonzero_scalar(), peer_pk.as_affine());
        let mut salt = [0u8; 130];
        salt[..65].copy_from_slice(pc_ephem_pub);
        salt[65..].copy_from_slice(viewer_ephem_pub);
        let hk = Hkdf::<Sha256>::new(Some(&salt), shared.raw_secret_bytes().as_slice());
        let mut okm = Zeroizing::new([0u8; 64]);
        hk.expand(SESSION_INFO, okm.as_mut()).map_err(|_| AppError::Crypto)?;
        let mut k_pc = Zeroizing::new([0u8; 32]);
        let mut k_viewer = Zeroizing::new([0u8; 32]);
        k_pc.copy_from_slice(&okm[..32]);
        k_viewer.copy_from_slice(&okm[32..]);

        if is_pc {
            Ok(Self {
                tx_key: k_pc,
                rx_key: k_viewer,
                tx_dir: DIR_PC_TO_VIEWER,
                rx_dir: DIR_VIEWER_TO_PC,
                tx_seq: 1,
                rx_seq_next: 1,
            })
        } else {
            Ok(Self {
                tx_key: k_viewer,
                rx_key: k_pc,
                tx_dir: DIR_VIEWER_TO_PC,
                rx_dir: DIR_PC_TO_VIEWER,
                tx_seq: 1,
                rx_seq_next: 1,
            })
        }
    }

    fn nonce_and_aad(dir: u8, seq: u64) -> ([u8; 12], [u8; 10]) {
        let seq_be = seq.to_be_bytes();
        let mut nonce = [0u8; 12];
        nonce[0] = dir;
        nonce[4..12].copy_from_slice(&seq_be);
        let mut aad = [0u8; 10];
        aad[0] = 0x01;
        aad[1] = dir;
        aad[2..10].copy_from_slice(&seq_be);
        (nonce, aad)
    }

    pub fn seal(&mut self, plaintext: &[u8]) -> Result<Vec<u8>> {
        let seq = self.tx_seq;
        self.tx_seq = self.tx_seq.checked_add(1).ok_or(AppError::Crypto)?;
        let (nonce, aad) = Self::nonce_and_aad(self.tx_dir, seq);
        let ct = Aes256Gcm::new((&*self.tx_key).into())
            .encrypt(&Nonce::from(nonce), Payload { msg: plaintext, aad: &aad })
            .map_err(|_| AppError::Crypto)?;
        let mut out = Vec::with_capacity(9 + ct.len());
        out.push(FRAME_DATA);
        out.extend_from_slice(&seq.to_be_bytes());
        out.extend_from_slice(&ct);
        Ok(out)
    }

    pub fn open(&mut self, frame: &[u8]) -> Result<Vec<u8>> {
        if frame.len() < 9 + 16 || frame[0] != FRAME_DATA {
            return Err(AppError::Crypto);
        }
        let seq = u64::from_be_bytes(frame[1..9].try_into().map_err(|_| AppError::Crypto)?);
        if seq < self.rx_seq_next {
            return Err(AppError::Crypto);
        }
        let (nonce, aad) = Self::nonce_and_aad(self.rx_dir, seq);
        let pt = Aes256Gcm::new((&*self.rx_key).into())
            .decrypt(&Nonce::from(nonce), Payload { msg: &frame[9..], aad: &aad })
            .map_err(|_| AppError::Crypto)?;
        self.rx_seq_next = seq.checked_add(1).ok_or(AppError::Crypto)?;
        Ok(pt)
    }
}

pub fn derive_qr_pair_key(pair_secret: &[u8], pair_id: &str) -> Result<Zeroizing<[u8; 32]>> {
    let hk = Hkdf::<Sha256>::new(Some(pair_id.as_bytes()), pair_secret);
    let mut key = Zeroizing::new([0u8; 32]);
    hk.expand(QR_PAIR_INFO, key.as_mut()).map_err(|_| AppError::Crypto)?;
    Ok(key)
}

pub fn pair_transcript(mode: u8, pair_id: &str, pc_ephem: &[u8], br_ephem: &[u8], nonce: &[u8; 32]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(PAIR_TRANSCRIPT_DOMAIN);
    h.update([mode, pair_id.len() as u8]);
    h.update(pair_id.as_bytes());
    h.update(pc_ephem);
    h.update(br_ephem);
    h.update(nonce);
    h.finalize().into()
}

pub fn pair_commit(br_ephem: &[u8; 65], nonce: &[u8; 32]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(PAIR_COMMIT_DOMAIN);
    h.update(br_ephem);
    h.update(nonce);
    h.finalize().into()
}

pub fn derive_manual_pair_keys(
    my_ephem_sk: &SecretKey,
    peer_ephem_pub: &[u8; 65],
    transcript: &[u8; 32],
) -> Result<(Zeroizing<[u8; 32]>, String)> {
    let peer_pk = parse_pubkey(peer_ephem_pub)?;
    let shared = diffie_hellman(my_ephem_sk.to_nonzero_scalar(), peer_pk.as_affine());
    let hk = Hkdf::<Sha256>::new(Some(transcript), shared.raw_secret_bytes().as_slice());
    let mut key = Zeroizing::new([0u8; 32]);
    hk.expand(MANUAL_PAIR_INFO, key.as_mut()).map_err(|_| AppError::Crypto)?;
    let mut sas_bytes = [0u8; 4];
    hk.expand(MANUAL_SAS_INFO, &mut sas_bytes).map_err(|_| AppError::Crypto)?;
    let code = u32::from_be_bytes(sas_bytes) % 1_000_000;
    let sas = format!("{:03} {:03}", code / 1000, code % 1000);
    Ok((key, sas))
}

fn pair_blob_aad(dir: u8, pair_id: &str) -> Vec<u8> {
    [PAIR_BLOB_DOMAIN, &[dir], pair_id.as_bytes()].concat()
}

pub fn seal_pair_blob(key: &[u8; 32], dir: u8, pair_id: &str, plaintext: &[u8]) -> Result<String> {
    let nonce = random_bytes::<12>();
    let aad = pair_blob_aad(dir, pair_id);
    let ct = Aes256Gcm::new(key.into())
        .encrypt(&Nonce::from(nonce), Payload { msg: plaintext, aad: &aad })
        .map_err(|_| AppError::Crypto)?;
    let mut out = Vec::with_capacity(12 + ct.len());
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    Ok(URL_SAFE_NO_PAD.encode(&out))
}

pub fn open_pair_blob(key: &[u8; 32], dir: u8, pair_id: &str, b64: &str) -> Result<Vec<u8>> {
    let blob = URL_SAFE_NO_PAD.decode(b64).map_err(|_| AppError::Crypto)?;
    if blob.len() < 12 + 16 {
        return Err(AppError::Crypto);
    }
    let mut nonce = [0u8; 12];
    nonce.copy_from_slice(&blob[..12]);
    let aad = pair_blob_aad(dir, pair_id);
    Aes256Gcm::new(key.into())
        .decrypt(&Nonce::from(nonce), Payload { msg: &blob[12..], aad: &aad })
        .map_err(|_| AppError::Crypto)
}

fn device_bind_message(transcript: &[u8; 32], device_id: Uuid, device_pub: &[u8]) -> Vec<u8> {
    [DEVICE_BIND_DOMAIN, transcript, device_id.as_bytes(), device_pub].concat()
}

fn pc_bind_message(transcript: &[u8; 32], pc_id: Uuid, pc_pub: &[u8], device_id: Uuid) -> Vec<u8> {
    [PC_BIND_DOMAIN, transcript, pc_id.as_bytes(), pc_pub, device_id.as_bytes()].concat()
}

pub fn verify_device_binding(device_pub: &[u8], transcript: &[u8; 32], device_id: Uuid, sig: &[u8]) -> Result<()> {
    let vk = VerifyingKey::from_sec1_bytes(device_pub).map_err(|_| AppError::Crypto)?;
    let sig = Signature::from_slice(sig).map_err(|_| AppError::Crypto)?;
    vk.verify(&device_bind_message(transcript, device_id, device_pub), &sig).map_err(|_| AppError::Crypto)
}

#[cfg(test)]
pub fn sign_device_binding(device: &SigningKey, transcript: &[u8; 32], device_id: Uuid, device_pub: &[u8]) -> Vec<u8> {
    let sig: Signature = device.sign(&device_bind_message(transcript, device_id, device_pub));
    sig.to_bytes().to_vec()
}

pub fn sign_pc_binding(signing: &SigningKey, transcript: &[u8; 32], pc_id: Uuid, device_id: Uuid) -> Vec<u8> {
    let pc_pub = signing.verifying_key().to_encoded_point(false);
    let sig: Signature = signing.sign(&pc_bind_message(transcript, pc_id, pc_pub.as_bytes(), device_id));
    sig.to_bytes().to_vec()
}
