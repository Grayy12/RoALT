use crate::App;
use crate::error::{AppError, Result};
use crate::model::DiscordStatus;
use crate::vault::Secret;

const DISCORD_AAD: &[u8] = b"roalt.discord.webhook";
pub(crate) const KEY: &str = "discord_webhook";
pub(super) const HOSTS: [&str; 6] = [
    "discord.com",
    "ptb.discord.com",
    "canary.discord.com",
    "discordapp.com",
    "ptb.discordapp.com",
    "canary.discordapp.com",
];

#[derive(Debug)]
pub struct Webhook {
    pub url: Secret,
    pub id: String,
}

pub fn parse_webhook(raw: &str) -> Result<Webhook> {
    let bad = || AppError::Invalid(tr!("Paste a Discord webhook URL: https://discord.com/api/webhooks/<id>/<token>."));
    let u = url::Url::parse(raw.trim()).map_err(|_| bad())?;
    let host = u.host_str().filter(|h| HOSTS.contains(h)).ok_or_else(bad)?;
    if u.scheme() != "https" || !u.username().is_empty() || u.password().is_some() || u.port().is_some() {
        return Err(bad());
    }
    if u.query().is_some() || u.fragment().is_some() {
        return Err(bad());
    }
    let parts: Vec<&str> = u.path_segments().ok_or_else(bad)?.collect();
    let [api, webhooks, id, token] = parts[..] else { return Err(bad()) };
    let id_ok = (1..=25).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit());
    let token_ok =
        (1..=128).contains(&token.len()) && token.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if api != "api" || webhooks != "webhooks" || !id_ok || !token_ok {
        return Err(bad());
    }
    Ok(Webhook { url: Secret::new(format!("https://{host}/api/webhooks/{id}/{token}")), id: id.to_owned() })
}

pub fn parse_ping(raw: &str) -> Result<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(String::new());
    }
    let (role, id) = match raw.strip_prefix("<@").and_then(|r| r.strip_suffix('>')) {
        Some(inner) => match inner.strip_prefix('&') {
            Some(id) => (true, id),
            None => (false, inner.strip_prefix('!').unwrap_or(inner)),
        },
        None => (false, raw),
    };
    if !(1..=25).contains(&id.len()) || !id.bytes().all(|b| b.is_ascii_digit()) {
        return Err(AppError::Invalid(tr!("Ping takes a Discord user ID (only digits), or a role as <@&id>.")));
    }
    Ok(if role { format!("<@&{id}>") } else { format!("<@{id}>") })
}

pub(super) fn masked(id: &str) -> String {
    format!("…{}", &id[id.len().saturating_sub(4)..])
}

pub(super) fn webhook(s: &App) -> Result<Option<Webhook>> {
    let Some(stored) = s.db.setting_value(KEY)? else { return Ok(None) };
    let blob = hex::decode(&stored).map_err(|_| AppError::Crypto)?;
    parse_webhook(s.vault.decrypt_secret(DISCORD_AAD, &blob)?.expose()).map(Some)
}

pub fn stored_url(s: &App) -> Option<zeroize::Zeroizing<String>> {
    webhook(s).ok().flatten().map(|h| h.url.expose().to_owned().into())
}

pub fn reencrypt_webhook(s: &App, new_key: &[u8; 32]) -> Result<Option<String>> {
    let Some(stored) = s.db.setting_value(KEY)? else { return Ok(None) };
    let blob = hex::decode(&stored).map_err(|_| AppError::Crypto)?;
    let rotated = s.vault.reencrypt_with_key(new_key, DISCORD_AAD, &blob)?;
    Ok(Some(hex::encode(&rotated)))
}

pub fn status(s: &App) -> Result<DiscordStatus> {
    match webhook(s) {
        Ok(hook) => Ok(DiscordStatus { configured: hook.is_some(), webhook: hook.map(|h| masked(&h.id)) }),
        Err(AppError::Locked) => Ok(DiscordStatus { configured: s.db.setting_value(KEY)?.is_some(), webhook: None }),
        Err(e) => Err(e),
    }
}

pub fn set(s: &App, url: Option<&str>) -> Result<DiscordStatus> {
    match url.map(str::trim).filter(|u| !u.is_empty()) {
        Some(u) => {
            let hook = parse_webhook(u)?;
            let blob = s.vault.encrypt(DISCORD_AAD, hook.url.expose().as_bytes())?;
            s.db.set_setting_value(KEY, Some(&hex::encode(&blob)))?;
            *s.discord.configured_cache.lock().unwrap_or_else(|e| e.into_inner()) = Some(true);
            log::info!("discord webhook set (id ending {})", masked(&hook.id));
        }
        None => {
            s.db.set_setting_value(KEY, None)?;
            *s.discord.configured_cache.lock().unwrap_or_else(|e| e.into_inner()) = Some(false);
            s.discord.outbox().queue.clear();
            log::info!("discord webhook removed");
        }
    }
    status(s)
}

pub fn configured(s: &App) -> bool {
    let mut cache = s.discord.configured_cache.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(v) = *cache {
        return v;
    }
    let v = s.db.setting_value(KEY).is_ok_and(|v| v.is_some());
    *cache = Some(v);
    v
}
