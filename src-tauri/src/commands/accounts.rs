use tauri::{AppHandle, Manager, State};

use super::sign_in::record_cookie_error;
use super::{
    accounts_changed, blocking, check_fps, check_group_defaults, not_too_many, now_ms, presence_of, stored_cookie,
    unlocked,
};
use crate::error::{AppError, Result};
use crate::model::*;
use crate::{App, webview};

#[tauri::command(async)]
pub fn accounts_list(s: State<'_, App>) -> Result<Vec<AccountSummary>> {
    s.db.accounts()
}

#[tauri::command(async)]
pub fn account_update(app: AppHandle, s: State<'_, App>, id: i64, mut patch: AccountPatch) -> Result<AccountSummary> {
    unlocked(&s)?;
    if let Some(p) = patch.profile.take() {
        crate::performance::check(&p, &s.db.settings()?)?;
        patch.profile = Some(crate::performance::per_client(p));
    }
    if let Some(a) = &patch.launch_args {
        crate::launcher::launch_args(a)?;
    }
    if let Some(f) = patch.fps_cap {
        check_fps(f)?;
    }
    if let Some(f) = &patch.custom_flags {
        crate::launcher::flags::check(f)?;
    }
    s.db.update_account(id, &patch)?;
    accounts_changed(&app);
    s.db.account(id)
}

#[tauri::command(async)]
pub fn accounts_reorder(app: AppHandle, s: State<'_, App>, ids: Vec<i64>) -> Result<()> {
    unlocked(&s)?;
    not_too_many(&ids)?;
    s.db.reorder_accounts(&ids)?;
    accounts_changed(&app);
    Ok(())
}

#[tauri::command]
pub async fn accounts_remove(app: AppHandle, ids: Vec<i64>) -> Result<()> {
    blocking(move || -> Result<()> {
        let s = app.state::<App>();
        unlocked(&s)?;
        not_too_many(&ids)?;
        #[cfg(target_os = "linux")]
        let users: Vec<i64> = ids.iter().filter_map(|&id| Some(s.db.account(id).ok()?.user_id)).collect();
        s.db.remove_accounts(&ids)?;
        accounts_changed(&app);
        let dir = s.data_dir.clone();
        #[cfg(target_os = "linux")]
        users.into_iter().for_each(|id| crate::launcher::sober::forget_account(&dir, id));
        std::thread::spawn(move || ids.into_iter().for_each(|id| webview::remove_account_profile(&app, &dir, id)));
        Ok(())
    })
    .await?
}

const HEADSHOT_TTL_MS: i64 = 6 * 60 * 60 * 1000;

#[tauri::command(async)]
pub fn accounts_robux(s: State<'_, App>) -> Result<Vec<(i64, i64)>> {
    let robux = |json: &str| serde_json::from_str::<serde_json::Value>(json).ok()?.get("robux")?.as_i64();
    Ok(s.db
        .accounts_cached("info:", None)?
        .into_iter()
        .filter_map(|(id, _, cached)| Some((id, robux(&cached?.0)?)))
        .collect())
}

#[tauri::command]
pub async fn account_info(app: AppHandle, s: State<'_, App>, id: i64, refresh: bool) -> Result<AccountInfo> {
    let a = s.db.account(id)?;
    let key = format!("info:{}", a.user_id);
    let ttl = s.db.settings()?.cache_minutes as i64 * 60_000;
    if !refresh
        && let Some((json, _)) = s.db.cache_get(&key, ttl, now_ms())?
        && let Ok(mut info) = serde_json::from_str::<AccountInfo>(&json).inspect_err(|e| {
            log::debug!("cached info of account {id} unreadable: {:?} at {}:{}", e.classify(), e.line(), e.column())
        })
    {
        if now_ms() - info.fetched_at > 60_000
            && let Ok(rows) = s.api.presence(id, &stored_cookie(&s, id)?, &[a.user_id]).await
        {
            info.presence = rows.into_iter().find(|p| p.user_id == a.user_id).map(presence_of);
        }
        return Ok(info);
    }
    let cookie = stored_cookie(&s, id)?;
    let uid = a.user_id;
    let one = [uid];
    let (details, heads, robux, premium, plus, counts, presence, email, two_step, pin, phone, age) = tokio::join!(
        s.api.user_details(id, Some(&cookie), uid),
        s.api.headshots(&one),
        s.api.robux(id, &cookie),
        s.api.premium(id, &cookie, uid),
        s.api.plus(&one),
        s.api.social_counts(uid),
        s.api.presence(id, &cookie, &one),
        s.api.email_verified(id, &cookie),
        s.api.two_step_methods(id, &cookie, uid),
        s.api.pin_enabled(id, &cookie),
        s.api.phone_verified(id, &cookie),
        async {
            if crate::roblox_api::endpoints::AGE_VERIFIED_ON {
                Some(s.api.age_checked(id, &cookie).await)
            } else {
                None
            }
        },
    );
    let mut unavailable = Vec::new();
    let mut asked = 0;
    let mut part = |name: &str, ok: bool| {
        asked += 1;
        if !ok {
            unavailable.push(name.to_owned());
        }
    };
    part("profile", details.is_ok());
    part("avatar", heads.as_ref().is_ok_and(|h| h.contains_key(&uid)));
    part("robux", robux.is_ok());
    part("friends", counts.is_ok());
    part("presence", presence.as_ref().is_ok_and(|p| !p.is_empty()));
    part("email", email.is_ok());
    part("2-step", two_step.is_ok());
    part("pin", pin.is_ok());
    part("phone", phone.is_ok());
    if let Some(age) = &age {
        part("age", age.is_ok());
    }
    let subscription = match (plus.as_ref().ok().and_then(|p| p.get(&uid).copied()), premium.as_ref().ok().copied()) {
        (Some(true), _) => Some(Subscription::Plus),
        (_, Some(true)) => Some(Subscription::Premium),
        (Some(false), _) => Some(Subscription::None),
        (None, _) => None,
    };
    part("subscription", subscription.is_some());

    let robux = match robux {
        Ok(r) => Some(r),
        Err(e) => {
            if record_cookie_error(&app, &s, id, &e)? || unavailable.len() == asked {
                return Err(e);
            }
            None
        }
    };
    let details = details.ok();
    let counts = counts.ok();
    let info = AccountInfo {
        account_id: id,
        user_id: uid,
        username: details.as_ref().map_or(a.username.clone(), |d| d.name.clone()),
        display_name: details.as_ref().map_or(a.display_name.clone(), |d| d.display_name.clone()),
        description: details.as_ref().map(|d| d.description.clone()).unwrap_or_default(),
        created: details.as_ref().and_then(|d| d.created.clone()),
        is_banned: details.as_ref().is_some_and(|d| d.is_banned),
        verified_badge: details.as_ref().is_some_and(|d| d.has_verified_badge),
        headshot_url: heads.ok().and_then(|mut h| h.remove(&uid)),
        robux,
        subscription,
        friends: counts.map(|c| c.friends),
        followers: counts.map(|c| c.followers),
        following: counts.map(|c| c.following),
        email_verified: email.ok(),
        two_step_methods: two_step.ok(),
        pin_enabled: pin.ok(),
        phone_verified: phone.ok(),
        age_checked: age.and_then(Result::ok),
        presence: presence.ok().and_then(|p| p.into_iter().find(|p| p.user_id == uid)).map(presence_of),
        fetched_at: now_ms(),
        unavailable,
    };
    let json = serde_json::to_string(&info).map_err(|e| AppError::Internal(e.to_string()))?;
    s.db.cache_put(&key, &json, info.fetched_at)?;
    if let Some(url) = &info.headshot_url {
        s.db.cache_put(&format!("headshot:{uid}"), url, info.fetched_at)?;
    }
    Ok(info)
}

#[tauri::command(async)]
pub fn account_info_cached(s: State<'_, App>, id: i64) -> Result<Option<AccountInfo>> {
    unlocked(&s)?;
    let user_id = s.db.account(id)?.user_id;
    let Some((json, _)) = s.db.cache_get(&format!("info:{user_id}"), i64::MAX / 2, now_ms())? else { return Ok(None) };
    Ok(serde_json::from_str(&json).ok())
}

#[tauri::command]
pub async fn accounts_headshots(s: State<'_, App>) -> Result<Vec<Headshot>> {
    let now = now_ms();
    let mut out = Vec::new();
    let mut missing = Vec::new();
    for (account_id, user_id, cached) in s.db.accounts_cached("headshot:", None)? {
        match cached.filter(|(_, at)| *at >= now - HEADSHOT_TTL_MS) {
            Some((url, _)) => out.push(Headshot { account_id, url }),
            None => missing.push((account_id, user_id)),
        }
    }
    if !missing.is_empty() {
        let user_ids: Vec<i64> = missing.iter().map(|&(_, user_id)| user_id).collect();
        match s.api.headshots(&user_ids).await {
            Ok(urls) => {
                for (account_id, user_id) in missing {
                    if let Some(url) = urls.get(&user_id) {
                        s.db.cache_put(&format!("headshot:{user_id}"), url, now)?;
                        out.push(Headshot { account_id, url: url.clone() });
                    }
                }
            }
            Err(e) => log::warn!("could not fetch avatars: {e}"),
        }
    }
    Ok(out)
}

#[tauri::command]
pub async fn accounts_presence(s: State<'_, App>, ids: Vec<i64>) -> Result<Vec<AccountPresence>> {
    use futures_util::StreamExt;
    let ids: std::collections::HashSet<i64> = ids.into_iter().collect();
    let s: &App = &s;
    let asked = s.db.accounts()?.into_iter().filter(|a| ids.contains(&a.id) && a.status == AccountStatus::Valid);
    let answers: Vec<Option<AccountPresence>> = futures_util::stream::iter(asked)
        .map(
            |a| async move { own_presence(s, &a).await.map(|presence| AccountPresence { account_id: a.id, presence }) },
        )
        .buffered(PRESENCE_AT_ONCE)
        .collect()
        .await;
    Ok(answers.into_iter().flatten().collect())
}

const PRESENCE_AT_ONCE: usize = 8;

pub(crate) async fn own_presence(s: &App, a: &AccountSummary) -> Option<Presence> {
    let cookie = match stored_cookie(s, a.id) {
        Ok(c) => c,
        Err(AppError::Locked) => return None,
        Err(e) => {
            log::debug!("presence: cookie of account {} unusable: {e}", a.id);
            return None;
        }
    };
    match s.api.presence(a.id, &cookie, &[a.user_id]).await {
        Ok(rows) => rows.into_iter().find(|p| p.user_id == a.user_id).map(presence_of),
        Err(e) => {
            log::info!("presence of account {} unavailable: {e}", a.id);
            None
        }
    }
}

pub const BEFRIEND_MAX: usize = 20;

#[tauri::command]
pub async fn accounts_befriend(app: AppHandle, s: State<'_, App>, ids: Vec<i64>) -> Result<FriendReport> {
    use crate::roblox_api::types::FriendStatus;
    unlocked(&s)?;
    #[derive(Clone, Copy)]
    struct Befriender {
        id: i64,
        user_id: i64,
    }
    let accts: Vec<Befriender> =
        s.db.accounts()?
            .into_iter()
            .filter(|a| ids.contains(&a.id) && a.status == AccountStatus::Valid)
            .map(|a| Befriender { id: a.id, user_id: a.user_id })
            .collect();
    if accts.len() > BEFRIEND_MAX {
        return Err(AppError::Invalid(tr!("Make friends takes up to {max} accounts at a time.", max = BEFRIEND_MAX)));
    }
    let cookie = |id: i64| stored_cookie(&s, id).map_err(|e| (id, e));
    let api = &s.api;
    let accept = |by: i64, from_user: i64| async move {
        let c = cookie(by)?;
        api.accept_friend(by, &c, from_user).await.map_err(|e| (by, e))
    };
    let mut report = FriendReport::default();
    let mut dead = std::collections::HashSet::new();
    let mut captcha = std::collections::HashSet::new();
    type Ids = std::collections::HashSet<i64>;
    let note = |report: &mut FriendReport, dead: &mut Ids, captcha: &mut Ids, id: i64, e: AppError| -> Result<()> {
        if matches!(e, AppError::Challenge) {
            if captcha.insert(id) {
                report.challenged.push(id);
            }
        } else if matches!(e, AppError::CookieInvalid | AppError::BoundSessionRequired) {
            dead.insert(id);
            record_cookie_error(&app, &s, id, &e)?;
        } else {
            log::info!("befriend: account {id}: {e}");
        }
        Ok(())
    };
    for (i, &Befriender { id: a_id, user_id: a_user }) in accts.iter().enumerate() {
        unlocked(&s)?;
        s.vault.touch();
        let rest = &accts[i + 1..];
        let others: Vec<i64> = rest.iter().map(|b| b.user_id).collect();
        let statuses = if dead.contains(&a_id) {
            None
        } else {
            let asked = async {
                let c = cookie(a_id)?;
                api.friend_statuses(a_id, &c, a_user, &others).await.map_err(|e| (a_id, e))
            };
            match asked.await {
                Ok(m) => Some(m),
                Err((id, e)) => {
                    note(&mut report, &mut dead, &mut captcha, id, e)?;
                    None
                }
            }
        };
        let Some(statuses) = statuses else {
            report.failed += rest.len() as u32;
            continue;
        };
        for &Befriender { id: b_id, user_id: b_user } in rest {
            let status = statuses.get(&b_user).copied().unwrap_or(FriendStatus::NotFriends);
            let step = befriend_step(status, dead.contains(&a_id), captcha.contains(&a_id), dead.contains(&b_id));
            let done = match step {
                BefriendStep::Skip => {
                    report.already += 1;
                    continue;
                }
                BefriendStep::Fail => {
                    report.failed += 1;
                    continue;
                }
                BefriendStep::Accept { by_b: false } => accept(a_id, b_user).await,
                BefriendStep::Accept { by_b: true } => accept(b_id, a_user).await,
                BefriendStep::RequestThenAccept => {
                    let sent = async {
                        let c = cookie(a_id)?;
                        api.request_friendship(a_id, &c, b_user).await.map_err(|e| (a_id, e))
                    };
                    match sent.await {
                        Ok(()) => accept(b_id, a_user).await,
                        Err(e) => Err(e),
                    }
                }
            };
            match done {
                Ok(()) => report.added += 1,
                Err((id, e)) => {
                    report.failed += 1;
                    note(&mut report, &mut dead, &mut captcha, id, e)?;
                }
            }
        }
    }
    Ok(report)
}

#[derive(Debug, PartialEq, Eq)]
enum BefriendStep {
    Skip,
    Fail,
    Accept { by_b: bool },
    RequestThenAccept,
}

fn befriend_step(
    status: crate::roblox_api::types::FriendStatus,
    a_dead: bool,
    a_captcha: bool,
    b_dead: bool,
) -> BefriendStep {
    use crate::roblox_api::types::FriendStatus;
    match status {
        FriendStatus::Friends => BefriendStep::Skip,
        FriendStatus::RequestReceived if a_dead => BefriendStep::Fail,
        FriendStatus::RequestReceived => BefriendStep::Accept { by_b: false },
        FriendStatus::RequestSent if b_dead => BefriendStep::Fail,
        FriendStatus::RequestSent => BefriendStep::Accept { by_b: true },
        FriendStatus::NotFriends if a_dead || a_captcha || b_dead => BefriendStep::Fail,
        FriendStatus::NotFriends => BefriendStep::RequestThenAccept,
    }
}

fn action_error(app: &AppHandle, s: &App, account_id: i64, e: AppError) -> AppError {
    if matches!(e, AppError::Challenge) {
        return AppError::Invalid(tr!("Roblox wants a verification for this: do it on roblox.com, then try again."));
    }
    match record_cookie_error(app, s, account_id, &e) {
        Err(stored) => stored,
        Ok(_) => e,
    }
}

#[tauri::command]
pub async fn robux_transactions(
    app: AppHandle,
    s: State<'_, App>,
    account_id: i64,
    kind: RobuxKind,
) -> Result<Vec<RobuxTransaction>> {
    unlocked(&s)?;
    let user_id = s.db.account(account_id)?.user_id;
    let cookie = stored_cookie(&s, account_id)?;
    s.api.transactions(account_id, &cookie, user_id, kind).await.map_err(|e| action_error(&app, &s, account_id, e))
}

#[tauri::command]
pub async fn robux_totals(app: AppHandle, s: State<'_, App>, account_id: i64) -> Result<RobuxTotals> {
    unlocked(&s)?;
    let user_id = s.db.account(account_id)?.user_id;
    let cookie = stored_cookie(&s, account_id)?;
    s.api.transaction_totals(account_id, &cookie, user_id).await.map_err(|e| action_error(&app, &s, account_id, e))
}

#[tauri::command(async)]
pub fn groups_list(s: State<'_, App>) -> Result<Vec<Group>> {
    s.db.groups()
}
#[tauri::command(async)]
pub fn group_save(app: AppHandle, s: State<'_, App>, input: GroupInput) -> Result<Group> {
    unlocked(&s)?;
    if let Some(d) = &input.defaults {
        check_group_defaults(d)?;
    }
    let g = s.db.save_group(&input)?;
    accounts_changed(&app);
    Ok(g)
}

#[tauri::command(async)]
pub fn group_remove(app: AppHandle, s: State<'_, App>, id: i64) -> Result<()> {
    unlocked(&s)?;
    s.db.remove_group(id)?;
    accounts_changed(&app);
    Ok(())
}

#[tauri::command(async)]
pub fn group_clear_overrides(app: AppHandle, s: State<'_, App>, id: i64) -> Result<u32> {
    unlocked(&s)?;
    let n = s.db.clear_group_overrides(id)?;
    accounts_changed(&app);
    Ok(n)
}

#[cfg(test)]
mod befriend_tests {
    use super::{BefriendStep as S, befriend_step};
    use crate::roblox_api::types::FriendStatus as F;

    #[test]
    fn friends_always_skip() {
        for (a, c, b) in [(false, false, false), (true, true, true), (false, true, false)] {
            assert_eq!(befriend_step(F::Friends, a, c, b), S::Skip);
        }
    }

    #[test]
    fn received_is_accepted_by_a() {
        assert_eq!(befriend_step(F::RequestReceived, false, false, false), S::Accept { by_b: false });
        assert_eq!(befriend_step(F::RequestReceived, false, true, false), S::Accept { by_b: false });
        assert_eq!(befriend_step(F::RequestReceived, false, false, true), S::Accept { by_b: false });
        assert_eq!(befriend_step(F::RequestReceived, true, false, false), S::Fail);
    }

    #[test]
    fn sent_is_accepted_by_b() {
        assert_eq!(befriend_step(F::RequestSent, false, false, false), S::Accept { by_b: true });
        assert_eq!(befriend_step(F::RequestSent, true, false, false), S::Accept { by_b: true });
        assert_eq!(befriend_step(F::RequestSent, false, true, false), S::Accept { by_b: true });
        assert_eq!(befriend_step(F::RequestSent, false, false, true), S::Fail);
    }

    #[test]
    fn new_request_needs_both_and_no_captcha_on_a() {
        assert_eq!(befriend_step(F::NotFriends, false, false, false), S::RequestThenAccept);
        assert_eq!(befriend_step(F::NotFriends, true, false, false), S::Fail);
        assert_eq!(befriend_step(F::NotFriends, false, true, false), S::Fail);
        assert_eq!(befriend_step(F::NotFriends, false, false, true), S::Fail);
    }
}
