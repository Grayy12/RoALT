#[cfg(test)]
mod tests;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{Kdf, master};
use crate::error::{AppError, Result};

pub const MAGIC: &[u8; 8] = b"ROALTBK1";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupPayload {
    pub version: u32,
    pub exported_at: i64,
    pub accounts: Vec<BackupAccount>,
    pub groups: Vec<BackupGroup>,
    #[serde(default)]
    pub favourites: Vec<BackupFavourite>,
    #[serde(default)]
    pub settings: Option<serde_json::Value>,
    #[serde(default)]
    pub discord_webhook: Option<Zeroizing<String>>,
    #[serde(default)]
    pub game_rules: Vec<crate::model::GameRule>,
    #[serde(default)]
    pub remote_plus_key: Option<Zeroizing<String>>,
    #[serde(default)]
    pub timetable: Vec<BackupTimetableRule>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BackupTimetableRule {
    pub user_ids: Vec<i64>,
    pub favourites: Vec<String>,
    pub minute_of_day: i64,
    pub every_days: i64,
    pub starts_on: i64,
    pub start_closed: bool,
    pub enabled: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupFavourite {
    pub name: String,
    pub target: crate::model::LaunchTarget,
    pub user_ids: Vec<i64>,
    pub in_tray: bool,
    #[serde(default)]
    pub options: crate::model::FavouriteOptions,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupAccount {
    pub user_id: i64,
    pub username: String,
    pub display_name: String,
    pub alias: String,
    pub notes: String,
    pub favourite: bool,
    pub sort_order: i64,
    pub groups: Vec<String>,
    pub cookie: Zeroizing<String>,
    #[serde(default)]
    pub allow_disconnect: Option<bool>,
    #[serde(default)]
    pub rejoin_same_server: Option<bool>,
    #[serde(default)]
    pub launch_args: Option<String>,
    #[serde(default)]
    pub discord_muted: bool,
    #[serde(default)]
    pub fps_cap: Option<u32>,
    #[serde(default)]
    pub full_quality: bool,
    #[serde(default)]
    pub main: bool,
    #[serde(default)]
    pub custom_flags: Option<std::collections::BTreeMap<String, String>>,
    #[serde(default)]
    pub profile: Option<crate::performance::Profile>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupGroup {
    pub name: String,
    pub color: Option<String>,
    pub sort_order: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub defaults: Option<crate::model::GroupDefaults>,
}

pub const CONFIG_FORMAT: &str = "roalt-config";
pub const MAX_CONFIG_BYTES: u64 = 1 << 20;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigFile {
    pub format: String,
    pub version: u32,
    pub exported_at: i64,
    pub groups: Vec<BackupGroup>,
    pub favourites: Vec<BackupFavourite>,
    pub settings: serde_json::Value,
}

pub fn parse_config(bytes: &[u8]) -> Result<ConfigFile> {
    serde_json::from_slice::<ConfigFile>(bytes)
        .ok()
        .filter(|c| c.format == CONFIG_FORMAT && c.version == 1)
        .ok_or_else(|| AppError::Invalid(tr!("This isn't a RoALT settings file.")))
}

const HEADER_LEN: usize = MAGIC.len() + 3 * 4 + 16;
const SEAL_OVERHEAD: usize = 12 + 16;
const MAX_M_KIB: u32 = 1024 * 1024;
const MAX_T: u32 = 20;
const MAX_P: u32 = 16;

pub fn write(path: &Path, password: &str, payload: &BackupPayload) -> Result<()> {
    let kdf = master::new_recovery_kdf();
    let mut out = MAGIC.to_vec();
    for v in [kdf.m_kib, kdf.t, kdf.p] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&kdf.salt);
    let json = Zeroizing::new(serde_json::to_vec(payload).map_err(|e| {
        log::warn!("could not encode the backup ({:?})", e.classify());
        AppError::Internal(tr!("Could not encode the backup."))
    })?);
    let key = master::derive_key(password, &kdf)?;
    let sealed = master::seal(&key, &out, &json)?;
    out.extend_from_slice(&sealed);
    write_atomic(path, &out)
}

pub fn read(path: &Path, password: &str) -> Result<BackupPayload> {
    let not_backup = || AppError::Invalid(tr!("This isn't a RoALT backup."));
    if fs::metadata(path)?.len() > 64 << 20 {
        return Err(not_backup());
    }
    let bytes = fs::read(path)?;
    if bytes.len() < HEADER_LEN + SEAL_OVERHEAD || !bytes.starts_with(MAGIC) {
        log::debug!("not a backup: bad magic or truncated ({} bytes)", bytes.len());
        return Err(not_backup());
    }
    let (header, sealed) = bytes.split_at(HEADER_LEN);
    let word = |i: usize| u32::from_le_bytes([header[i], header[i + 1], header[i + 2], header[i + 3]]);
    let kdf = Kdf { m_kib: word(8), t: word(12), p: word(16), salt: header[20..].to_vec() };
    if kdf.m_kib > MAX_M_KIB || kdf.t > MAX_T || kdf.p > MAX_P {
        log::debug!("not a backup: absurd KDF cost (m {} KiB, t {}, p {})", kdf.m_kib, kdf.t, kdf.p);
        return Err(not_backup());
    }
    let key = master::derive_key(password, &kdf).map_err(|e| {
        log::debug!("not a backup: key derivation failed: {e}");
        not_backup()
    })?;
    let json = master::open(&key, header, sealed).map_err(|_| AppError::WrongPassword)?;
    serde_json::from_slice(&json).map_err(|e| {
        log::warn!("backup payload unreadable ({:?} at {}:{})", e.classify(), e.line(), e.column());
        not_backup()
    })
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let res = fs::File::create(&tmp)
        .and_then(|mut f| {
            f.write_all(bytes)?;
            f.sync_all()
        })
        .and_then(|()| fs::rename(&tmp, path));
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    Ok(res?)
}
