use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use super::alerts::AlertTimes;
use super::plus::{PlusConfig, parse_plus_keys};

#[derive(Clone, Copy, Debug)]
pub struct RateLimit {
    pub bytes_per_sec: f64,
    pub burst_bytes: f64,
    pub msgs_per_sec: f64,
    pub burst_msgs: f64,
}

#[derive(Clone, Debug)]
pub struct RelayConfig {
    pub registration_timeout: Duration,
    pub idle_timeout: Duration,
    pub ping_interval: Duration,
    pub write_timeout: Duration,
    pub queue_age_limit: Duration,
    pub purposeless_timeout: Duration,
    pub stale_subscription: Duration,
    pub max_connections: usize,
    pub max_connections_per_ip: usize,
    pub max_connections_per_v6_56: usize,
    pub max_connections_per_site: usize,
    pub max_connections_per_v6_32: usize,
    pub eviction_interval: Duration,
    pub socket_queue_budget: usize,
    pub global_queue_budget: usize,
    pub pc_rate: RateLimit,
    pub free_pc_rate: RateLimit,
    pub viewer_rate: RateLimit,
    pub ip_rate: RateLimit,
    pub control_rate: RateLimit,
    pub connect_rate: RateLimit,
    pub min_app_version: Option<(u32, u32, u32)>,
    pub trusted_proxies: Vec<IpAddr>,
    pub allowed_origins: Vec<String>,
    pub plus: Option<PlusConfig>,
    pub alert_times: AlertTimes,
    pub push_through: Option<SocketAddr>,
}

impl Default for RelayConfig {
    fn default() -> Self {
        Self {
            registration_timeout: Duration::from_secs(10),
            idle_timeout: Duration::from_secs(70),
            ping_interval: Duration::from_secs(25),
            write_timeout: Duration::from_secs(10),
            queue_age_limit: Duration::from_secs(15),
            purposeless_timeout: Duration::from_secs(30),
            stale_subscription: Duration::from_secs(120),
            max_connections: 4096,
            max_connections_per_ip: 32,
            max_connections_per_v6_56: 64,
            max_connections_per_site: 256,
            max_connections_per_v6_32: 1024,
            eviction_interval: Duration::from_secs(10),
            socket_queue_budget: 2 * 1024 * 1024,
            global_queue_budget: 256 * 1024 * 1024,
            pc_rate: RateLimit {
                bytes_per_sec: 4.0 * 1024.0 * 1024.0,
                burst_bytes: 8.0 * 1024.0 * 1024.0,
                msgs_per_sec: 400.0,
                burst_msgs: 800.0,
            },
            free_pc_rate: RateLimit {
                bytes_per_sec: 96.0 * 1024.0,
                burst_bytes: 512.0 * 1024.0,
                msgs_per_sec: 100.0,
                burst_msgs: 200.0,
            },
            viewer_rate: RateLimit {
                bytes_per_sec: 256.0 * 1024.0,
                burst_bytes: 1024.0 * 1024.0,
                msgs_per_sec: 200.0,
                burst_msgs: 400.0,
            },
            ip_rate: RateLimit {
                bytes_per_sec: 8.0 * 1024.0 * 1024.0,
                burst_bytes: 16.0 * 1024.0 * 1024.0,
                msgs_per_sec: 1000.0,
                burst_msgs: 2000.0,
            },
            control_rate: RateLimit {
                bytes_per_sec: f64::MAX,
                burst_bytes: f64::MAX,
                msgs_per_sec: 4.0,
                burst_msgs: 8.0,
            },
            connect_rate: RateLimit {
                bytes_per_sec: f64::MAX,
                burst_bytes: f64::MAX,
                msgs_per_sec: 10.0,
                burst_msgs: 20.0,
            },
            min_app_version: None,
            trusted_proxies: Vec::new(),
            allowed_origins: Vec::new(),
            plus: None,
            alert_times: AlertTimes::default(),
            push_through: None,
        }
    }
}

impl RelayConfig {
    pub fn from_env() -> Self {
        let mut cfg = Self::default();
        if let Some(n) = env_usize("RELAY_MAX_CONNS") {
            cfg.max_connections = n;
        }
        if let Some(n) = env_usize("RELAY_MAX_CONNS_PER_IP") {
            cfg.max_connections_per_ip = n;
        }
        let (total, per_ip) = (cfg.max_connections, cfg.max_connections_per_ip);
        cfg.max_connections_per_v6_56 = (total / 64).max(per_ip);
        cfg.max_connections_per_site = (total / 16).max(per_ip);
        cfg.max_connections_per_v6_32 = (total / 4).max(per_ip);
        if let Ok(raw) = std::env::var("RELAY_MIN_APP_VERSION")
            && !raw.trim().is_empty()
        {
            cfg.min_app_version = Some(
                parse_version(&raw)
                    .unwrap_or_else(|| panic!("RELAY_MIN_APP_VERSION must look like 1.4.0, got {raw:?}")),
            );
        }
        if let Ok(list) = std::env::var("RELAY_TRUSTED_PROXIES") {
            cfg.trusted_proxies = list
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| {
                    s.parse::<IpAddr>()
                        .unwrap_or_else(|_| panic!("RELAY_TRUSTED_PROXIES must list IP addresses, got {s:?}"))
                        .to_canonical()
                })
                .collect();
        }
        if let Ok(list) = std::env::var("RELAY_ALLOWED_ORIGINS") {
            cfg.allowed_origins = parse_origins(&list);
        }
        for (name, rate) in [("RELAY_PC_RATE", &mut cfg.pc_rate), ("RELAY_FREE_PC_RATE", &mut cfg.free_pc_rate)] {
            if let Some(kib) = env_usize(name) {
                assert!(kib > 0, "{name} must be at least 1 (KiB per second)");
                rate.bytes_per_sec = kib as f64 * 1024.0;
            }
        }
        cfg.plus = plus_from_env();
        cfg
    }
}

fn plus_from_env() -> Option<PlusConfig> {
    let keys = parse_plus_keys(&std::env::var("RELAY_PLUS_PUBLIC_KEYS").unwrap_or_default());
    let grace_until = env_usize("RELAY_GRACE_UNTIL").map(|secs| secs as u64);
    let everyone = env_flag("RELAY_ALL_PLUS");
    if keys.is_empty() {
        assert!(
            grace_until.is_none(),
            "RELAY_GRACE_UNTIL needs RELAY_PLUS_PUBLIC_KEYS: without keys nothing is limited"
        );
        return None;
    }
    Some(PlusConfig { keys, grace_until, everyone })
}

pub fn parse_origins(list: &str) -> Vec<String> {
    list.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            let lower = s.to_ascii_lowercase();
            let origin = lower.strip_suffix(":443").unwrap_or(&lower);
            let host = origin.strip_prefix("https://").filter(|h| !h.is_empty() && !h.contains(['/', '?', '#']));
            assert!(host.is_some(), "RELAY_ALLOWED_ORIGINS must list https:// origins without a path, got {s:?}");
            origin.to_owned()
        })
        .collect()
}

fn env_flag(name: &str) -> bool {
    match std::env::var(name).unwrap_or_default().trim() {
        "" | "0" => false,
        "1" => true,
        other => panic!("{name} must be 1 or 0, got {other:?}"),
    }
}

fn env_usize(name: &str) -> Option<usize> {
    let raw = std::env::var(name).ok().filter(|raw| !raw.trim().is_empty())?;
    Some(raw.trim().parse().unwrap_or_else(|_| panic!("{name} must be a positive integer, got {raw:?}")))
}

pub fn parse_version(raw: &str) -> Option<(u32, u32, u32)> {
    let core = raw.trim().split(['-', '+']).next()?;
    let mut parts = core.split('.').map(|p| p.parse::<u32>().ok());
    let v = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(v)
}
