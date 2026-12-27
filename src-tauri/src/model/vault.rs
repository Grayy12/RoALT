use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum VaultMode {
    Dpapi,
    Master,
}

#[derive(Serialize, TS, Clone, Debug)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct VaultStatus {
    pub mode: VaultMode,
    pub locked: bool,
    pub needs_master_setup: bool,
    pub accounts: u32,
    pub auto_lock_minutes: u32,
    pub has_recovery: bool,
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct AutoBackup {
    pub every_days: u32,
    pub keep: u32,
    pub folder: String,
}

impl Default for AutoBackup {
    fn default() -> Self {
        Self { every_days: 0, keep: 5, folder: String::new() }
    }
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AutoBackupLast {
    pub at: i64,
    #[ts(type = "number")]
    pub bytes: u64,
    pub error: Option<String>,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AutoBackupStatus {
    pub last: Option<AutoBackupLast>,
    pub kept: u32,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BackupCounts {
    pub accounts: u32,
    pub groups: u32,
    pub favourites: u32,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ConfigCounts {
    pub groups: u32,
    pub favourites: u32,
    pub left_out: u32,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ConfigDiff {
    pub new_groups: Vec<String>,
    pub new_favourites: Vec<String>,
    pub skipped_favourites: Vec<String>,
    pub settings_changed: Vec<String>,
}

#[derive(Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum ConflictPolicy {
    Skip,
    Replace,
}

#[derive(Serialize, TS, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ImportReport {
    pub added: u32,
    pub updated: u32,
    pub skipped: u32,
    pub failed: u32,
    pub settings: Option<bool>,
    #[serde(default)]
    pub failures: Vec<String>,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CookieExport {
    pub path: String,
    pub count: u32,
    pub skipped: u32,
    pub deletes_at: i64,
}

#[derive(Serialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum SecurityEventKind {
    UnlockFailed,
    UnlockedAfterFailures,
    CookieRevealed,
    CookieCopied,
    CookiesExported,
    BackupExported,
    BackupImported,
    AutoBackupSet,
    MasterSet,
    MasterChanged,
    MasterRemoved,
    RecoveryCreated,
    RecoveryUsed,
    DeviceApproved,
    DeviceRemoved,
}

impl SecurityEventKind {
    const ALL: [Self; 15] = [
        Self::UnlockFailed,
        Self::UnlockedAfterFailures,
        Self::CookieRevealed,
        Self::CookieCopied,
        Self::CookiesExported,
        Self::BackupExported,
        Self::BackupImported,
        Self::AutoBackupSet,
        Self::MasterSet,
        Self::MasterChanged,
        Self::MasterRemoved,
        Self::RecoveryCreated,
        Self::RecoveryUsed,
        Self::DeviceApproved,
        Self::DeviceRemoved,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::UnlockFailed => "unlock_failed",
            Self::UnlockedAfterFailures => "unlocked_after_failures",
            Self::CookieRevealed => "cookie_revealed",
            Self::CookieCopied => "cookie_copied",
            Self::CookiesExported => "cookies_exported",
            Self::BackupExported => "backup_exported",
            Self::BackupImported => "backup_imported",
            Self::AutoBackupSet => "auto_backup_set",
            Self::MasterSet => "master_set",
            Self::MasterChanged => "master_changed",
            Self::MasterRemoved => "master_removed",
            Self::RecoveryCreated => "recovery_created",
            Self::RecoveryUsed => "recovery_used",
            Self::DeviceApproved => "device_approved",
            Self::DeviceRemoved => "device_removed",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SecurityEvent {
    pub id: i64,
    pub at: i64,
    pub account_id: Option<i64>,
    pub kind: SecurityEventKind,
    pub detail: Option<String>,
}
