use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const MAX_TOKEN_LEN: usize = 1024;
const CLOCK_SKEW_SECS: u64 = 60;
const TOKEN_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    Free,
    Grace,
    Plus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Standing {
    pub tier: Tier,
    pub until_ms: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct PlusConfig {
    pub keys: Vec<PlusKey>,
    pub grace_until: Option<u64>,
    pub everyone: bool,
}

#[derive(Clone, Debug)]
pub struct PlusKey {
    kid: String,
    key: VerifyingKey,
}

#[derive(Deserialize)]
struct Header {
    alg: String,
    kid: String,
}

#[derive(Deserialize)]
struct Claims {
    v: u32,
    pc: Uuid,
    exp: u64,
}

pub fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub fn parse_plus_keys(list: &str) -> Vec<PlusKey> {
    list.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            parse_plus_key(s)
                .unwrap_or_else(|| panic!("RELAY_PLUS_PUBLIC_KEYS must list <kid>:<base64url P-256 point>, got {s:?}"))
        })
        .collect()
}

fn parse_plus_key(raw: &str) -> Option<PlusKey> {
    let (kid, point) = raw.split_once(':').filter(|(kid, _)| !kid.is_empty())?;
    let key = VerifyingKey::from_sec1_bytes(&URL_SAFE_NO_PAD.decode(point).ok()?).ok()?;
    Some(PlusKey { kid: kid.to_owned(), key })
}

impl PlusConfig {
    pub fn paid_until(&self, token: &str, pc_id: Uuid, now: u64) -> Option<u64> {
        if token.len() > MAX_TOKEN_LEN {
            return None;
        }
        let (signed, signature) = token.rsplit_once('.')?;
        let (header, claims) = signed.split_once('.')?;
        let header: Header = decode_json(header)?;
        if header.alg != "ES256" {
            return None;
        }
        let key = &self.keys.iter().find(|k| k.kid == header.kid)?.key;
        let signature = Signature::from_slice(&URL_SAFE_NO_PAD.decode(signature).ok()?).ok()?;
        key.verify(signed.as_bytes(), &signature).ok()?;
        let claims: Claims = decode_json(claims)?;
        (claims.v == TOKEN_VERSION && claims.pc == pc_id && still_paid(claims.exp, now)).then_some(claims.exp)
    }

    pub fn standing(&self, paid_until: Option<u64>, now: u64) -> Standing {
        let until = |tier, secs: u64| Standing { tier, until_ms: Some(secs.saturating_mul(1000)) };
        if self.everyone {
            return Standing { tier: Tier::Plus, until_ms: None };
        }
        if let Some(exp) = paid_until.filter(|exp| still_paid(*exp, now)) {
            return until(Tier::Plus, exp);
        }
        match self.grace_until {
            Some(end) if now < end => until(Tier::Grace, end),
            _ => Standing { tier: Tier::Free, until_ms: None },
        }
    }
}

fn still_paid(exp: u64, now: u64) -> bool {
    now < exp.saturating_add(CLOCK_SKEW_SECS)
}

fn decode_json<T: for<'de> Deserialize<'de>>(part: &str) -> Option<T> {
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(part).ok()?).ok()
}
