mod accounts;
mod clients;
mod discord;
mod economy;
mod games;
mod history;
mod launch;
mod performance;
mod platform;
mod players;
mod remote;
mod settings;
mod timetable;
mod updates;
mod vault;

use serde::Serialize;
use ts_rs::TS;

pub use accounts::{
    AccountInfo, AccountPatch, AccountStatus, AccountSummary, ClientPrefs, FriendReport, Group, GroupDefaults,
    GroupInput, Headshot, SignOutReport, Standing, Subscription,
};
#[cfg(windows)]
pub use clients::Bootstrapper;
pub use clients::{
    InstallProgress, Instance, InstanceState, MultiHealth, MultiInstanceStatus, NextAction, NextKind, RobloxClient,
};
pub use discord::{
    DiscordEvents, DiscordRpc, DiscordStatus, PingLevel, RpcActivity, RpcImage, RpcPreview, RpcStatusText,
};
pub use economy::{
    AccountValue, LimitedItem, Market, PlayerValue, RobuxKind, RobuxTotals, RobuxTransaction, RolimonsItem,
};
pub use games::{
    AgeRating, GameBadge, GameInfo, GamePass, GameSearch, GameServer, GameSort, GameStats, PopularGame, PrivateServer,
    PrivateServerPage, ServerOrder, ServerPage,
};
pub use history::{
    ActivityEvent, ActivityKind, Crash, CrashKind, NightReport, NightRow, PlayedServer, PlaytimeDay, PlaytimeRow,
    ServerVisit,
};
pub use launch::{
    BulkItem, BulkProgress, BulkRequest, BulkStage, Favourite, FavouriteInput, FavouriteOptions, FpsSource, LaunchInfo,
    LaunchTarget, ParsedInput, SameServer, ShortcutPlace,
};
#[cfg(test)]
pub use performance::TunerSettings;
pub use performance::{
    Adaptive, BandwidthStatus, ClientMetrics, FlagScope, FrameTiming, GameRule, Gpu, GpuAdapter, Limits, MemThrottle,
    Msaa, OwnUsage, RenderFlags, RenderMode, SystemUsage, TextureQuality, TunerAim, TunerMode,
};
pub use platform::{
    Check, CheckId, CheckLevel, DataDir, Feature, HostUse, LogsCleaned, MacPermissions, MonitorInfo, NetworkStatus,
    OsCheck, OsCheckId, PlatformCaps, PlatformOs,
};
pub use players::{
    AccountPresence, JoinCandidate, PlayerGame, PlayerGroup, PlayerPresence, PlayerStats, Presence, PresenceKind,
    RobloxBadge, UserRef,
};
pub use remote::{
    LEGACY_RELAY_URL, RemoteDevice, RemotePairPending, RemotePairSession, RemotePlan, RemotePlusPc, RemotePlusProblem,
    RemotePlusStatus, RemoteRole, RemoteSettings, RemoteState, RemoteStatus, RemoteTier,
};
pub use settings::{
    AntiAfk, Launcher, Look, LookBase, McpAccess, Settings, SettingsPatch, Theme, WindowLayout, WindowTitles,
};
pub use timetable::{TimetableInput, TimetableRule, TimetableRun, TimetableStop};
#[cfg(test)]
pub use updates::StanceLevel;
pub use updates::{
    AppUpdate, CopyCheck, CopyState, Extras, News, NewsItem, NewsSource, QaCode, QaStatus, QaUser, Sponsor, Stance,
};
pub use vault::{
    AutoBackup, AutoBackupLast, AutoBackupStatus, BackupCounts, ConfigCounts, ConfigDiff, ConflictPolicy, CookieExport,
    ImportReport, SecurityEvent, SecurityEventKind, VaultMode, VaultStatus,
};

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Notice {
    pub error: bool,
    pub message: String,
}

#[cfg(test)]
mod remote_settings_tests {
    use super::*;

    #[test]
    fn the_old_default_relay_loads_as_the_new_one() {
        let old: RemoteSettings =
            serde_json::from_str(r#"{"enabled":true,"relayUrl":"wss://roalt.dev/ws/remote"}"#).unwrap();
        assert_eq!(old.relay_url, RemoteSettings::default().relay_url);
        assert!(old.enabled);
        let custom: RemoteSettings = serde_json::from_str(r#"{"relayUrl":"wss://relay.example/ws"}"#).unwrap();
        assert_eq!(custom.relay_url, "wss://relay.example/ws");
        assert!(!serde_json::to_string(&old).unwrap().contains(LEGACY_RELAY_URL));
    }
}

#[cfg(test)]
mod activity_kind_tests {
    use super::*;

    #[test]
    fn every_kind_round_trips() {
        for k in ActivityKind::ALL {
            assert_eq!(ActivityKind::parse(k.as_str()), Some(k));
        }
        assert_eq!(ActivityKind::parse("nope"), None);
    }
}
