use std::collections::HashMap;

use reqwest::Method;
use serde_json::Value;

use super::types::{AuthenticatedUser, Profiles, TwoStepConfig};
use super::{Client, endpoints, field, json, types, valid_ids};
use crate::error::{AppError, Result};
use crate::model::{RobuxKind, RobuxTotals, RobuxTransaction, Standing};
use crate::vault::Secret;

const TICKET_HEADER: &str = "rbx-authentication-ticket";
const MEDIA_TYPES: [&str; 8] =
    ["Email", "SMS", "Authenticator", "RecoveryCode", "SecurityKey", "CrossDevice", "Password", "Passkey"];

impl Client {
    pub async fn authenticated_user(
        &self,
        account_id: i64,
        cookie: &Secret,
    ) -> Result<(AuthenticatedUser, Option<Secret>)> {
        let url = endpoints::USERS_AUTHENTICATED;
        let (_, body, rotated) = self.request(Method::GET, url, url, None, account_id, Some(cookie)).await?;
        Ok((json(&body)?, rotated))
    }

    pub async fn robux(&self, account_id: i64, cookie: &Secret) -> Result<i64> {
        let url = endpoints::CURRENCY;
        field(self.get(url, url, account_id, Some(cookie)).await?, "robux")
    }

    pub async fn premium(&self, account_id: i64, cookie: &Secret, user_id: i64) -> Result<bool> {
        self.get(endpoints::PREMIUM, &endpoints::fill(endpoints::PREMIUM, user_id), account_id, Some(cookie)).await
    }

    pub async fn plus(&self, user_ids: &[i64]) -> Result<HashMap<i64, bool>> {
        let (url, mut out) = (endpoints::PROFILES, HashMap::new());
        for chunk in valid_ids(user_ids).chunks(200) {
            let body = serde_json::json!({ "userIds": chunk, "fields": ["hasRobloxSubscription"] });
            let (_, bytes, _) = self.request(Method::POST, url, url, Some(&body), 0, None).await?;
            let page: Profiles = json(&bytes)?;
            let (rows, before) = (page.profile_details.len(), out.len());
            out.extend(page.profile_details.into_iter().filter_map(|p| Some((p.user_id, p.has_roblox_subscription?))));
            if out.len() - before < rows {
                log::debug!("plus: {} of {rows} profile(s) without hasRobloxSubscription", rows - (out.len() - before));
            }
        }
        Ok(out)
    }

    pub async fn email_verified(&self, account_id: i64, cookie: &Secret) -> Result<bool> {
        let url = endpoints::EMAIL;
        field(self.get(url, url, account_id, Some(cookie)).await?, "verified")
    }

    pub async fn age_checked(&self, account_id: i64, cookie: &Secret) -> Result<bool> {
        let url = endpoints::AGE_VERIFIED;
        field(self.get(url, url, account_id, Some(cookie)).await?, "isVerified")
    }

    pub async fn pin_enabled(&self, account_id: i64, cookie: &Secret) -> Result<bool> {
        let url = endpoints::PIN;
        field(self.get(url, url, account_id, Some(cookie)).await?, "isEnabled")
    }

    pub async fn phone_verified(&self, account_id: i64, cookie: &Secret) -> Result<bool> {
        let url = endpoints::PHONE;
        let v: Value = self.get(url, url, account_id, Some(cookie)).await?;
        if v.get("phone").is_some_and(Value::is_null) {
            return Ok(false);
        }
        field(v, "isVerified")
    }

    pub async fn two_step_methods(&self, account_id: i64, cookie: &Secret, user_id: i64) -> Result<Vec<String>> {
        let url = endpoints::fill(endpoints::TWO_STEP, user_id);
        let config: TwoStepConfig = self.get(endpoints::TWO_STEP, &url, account_id, Some(cookie)).await?;
        Ok(enabled_methods(config))
    }

    pub async fn not_approved(&self, account_id: i64, cookie: &Secret) -> Result<Value> {
        let url = endpoints::NOT_APPROVED;
        self.get(url, url, account_id, Some(cookie)).await
    }

    pub async fn client_assertion(&self, account_id: i64, cookie: &Secret) -> Result<Value> {
        let url = endpoints::CLIENT_ASSERTION;
        self.get(url, url, account_id, Some(cookie)).await
    }

    pub async fn warm_csrf(&self, account_id: i64, cookie: &Secret) {
        let _ = self.client_assertion(account_id, cookie).await;
    }

    pub async fn authentication_ticket(
        &self,
        account_id: i64,
        cookie: &Secret,
        assertion: Option<&Value>,
    ) -> Result<Secret> {
        let (url, empty) = (endpoints::AUTH_TICKET, Value::Object(Default::default()));
        let body = assertion.unwrap_or(&empty);
        let (headers, _, _) = self.request(Method::POST, url, url, Some(body), account_id, Some(cookie)).await?;
        let ticket = headers.get(TICKET_HEADER).and_then(|v| v.to_str().ok()).filter(|t| !t.is_empty());
        if ticket.is_none() {
            log::warn!("account {account_id}: auth ticket header missing or unreadable");
        }
        ticket.map(Secret::new).ok_or_else(|| AppError::Roblox("no ticket".into()))
    }

    pub async fn refresh_session(&self, cookie: &Secret) -> Result<Secret> {
        self.reissue(endpoints::SESSION_REFRESH, cookie).await
    }

    pub async fn sign_out_others(&self, cookie: &Secret) -> Result<Secret> {
        self.reissue(endpoints::LOGOUT_OTHERS, cookie).await
    }

    async fn reissue(&self, route: &'static str, cookie: &Secret) -> Result<Secret> {
        let body = Value::Object(Default::default());
        let (_, _, rotated) = self.request(Method::POST, route, route, Some(&body), 0, Some(cookie)).await?;
        rotated.ok_or_else(|| AppError::Roblox("no new cookie".into()))
    }

    pub async fn transactions(
        &self,
        account_id: i64,
        cookie: &Secret,
        user_id: i64,
        kind: RobuxKind,
    ) -> Result<Vec<RobuxTransaction>> {
        let route = endpoints::TRANSACTIONS;
        let url = endpoints::fill(route, user_id) + kind.path();
        let page: types::TransactionPage = self.get(route, &url, account_id, Some(cookie)).await?;
        let row = |t: types::TransactionRow| {
            let details = t.details.unwrap_or_default();
            RobuxTransaction {
                created: t.created,
                amount: t.currency.and_then(|c| c.amount).unwrap_or(0.0).round() as i64,
                what: details.name.or(details.place.and_then(|p| p.name)).unwrap_or_default(),
                who: t.agent.and_then(|a| a.name).unwrap_or_default(),
                pending: t.is_pending.unwrap_or(false),
            }
        };
        Ok(page.data.unwrap_or_default().into_iter().map(row).collect())
    }

    pub async fn transaction_totals(&self, account_id: i64, cookie: &Secret, user_id: i64) -> Result<RobuxTotals> {
        let route = endpoints::TRANSACTION_TOTALS;
        let t: types::TransactionTotals =
            self.get(route, &endpoints::fill(route, user_id), account_id, Some(cookie)).await?;
        let whole = |v: Option<f64>| v.map(|v| v.round() as i64);
        Ok(RobuxTotals {
            incoming: whole(t.incoming_robux_total),
            outgoing: whole(t.outgoing_robux_total),
            pending: whole(t.pending_robux_total),
        })
    }
}

pub(super) fn enabled_methods(config: TwoStepConfig) -> Vec<String> {
    let name = |v: &Value| match v {
        Value::Number(n) => MEDIA_TYPES.get(usize::try_from(n.as_u64()?).ok()?).copied(),
        Value::String(s) => MEDIA_TYPES.iter().find(|m| m.eq_ignore_ascii_case(s)).copied(),
        _ => None,
    };
    config
        .methods
        .iter()
        .filter(|m| m.enabled)
        .filter_map(|m| {
            let n = name(&m.media_type);
            if n.is_none() {
                log::debug!(
                    "2-step: unknown mediaType {:?}",
                    m.media_type.to_string().chars().take(64).collect::<String>()
                );
            }
            n
        })
        .filter(|n| !matches!(*n, "RecoveryCode" | "Password"))
        .map(String::from)
        .collect()
}

pub fn standing_of(v: &Value, now: i64) -> (Standing, Option<i64>) {
    let words = ["punishmentTypeDescription", "punishmentType"].iter().find_map(|k| match &v[k] {
        Value::Null => None,
        Value::String(s) => Some(s.trim().to_lowercase()).filter(|s| !s.is_empty()),
        other => Some(other.to_string()),
    });
    let Some(words) = words else { return (Standing::Good, None) };
    let until = v["endDate"].as_str().and_then(rfc3339_ms);
    if words.starts_with("warn") || words.starts_with("reminder") || until.is_some_and(|u| u <= now) {
        (Standing::Warned, None)
    } else {
        (Standing::Banned, until)
    }
}

fn rfc3339_ms(s: &str) -> Option<i64> {
    let d = time::OffsetDateTime::parse(s, &time::format_description::well_known::Rfc3339).ok()?;
    i64::try_from(d.unix_timestamp_nanos() / 1_000_000).ok()
}
