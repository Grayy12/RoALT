use crate::App;
use crate::error::{AppError, Result};
use crate::model::{AccountStatus, AccountSummary, Standing};

pub(crate) fn name_of(a: &AccountSummary) -> String {
    [&a.alias, &a.display_name, &a.username].into_iter().find(|n| !n.trim().is_empty()).cloned().unwrap_or_default()
}

pub(crate) fn shown_name(a: &AccountSummary, streamer: bool) -> String {
    if !streamer {
        return name_of(a);
    }
    match a.alias.trim() {
        "" => tr!("Account {id}", id = a.id),
        alias => alias.to_string(),
    }
}

pub(crate) fn check_accounts(s: &App, ids: &[i64], streamer: bool) -> Result<Vec<AccountSummary>> {
    if ids.is_empty() {
        return Err(AppError::Invalid(tr!("Pick at least one account.")));
    }
    if ids.iter().enumerate().any(|(i, id)| ids[..i].contains(id)) {
        return Err(AppError::Invalid(tr!("An account is in the list twice.")));
    }
    if s.vault.is_locked() {
        return Err(AppError::Locked);
    }
    if s.update.installing() {
        return Err(AppError::Invalid(crate::commands::launching::installing()));
    }
    ids.iter()
        .map(|&id| {
            let a = s.db.effective(id)?;
            let name = shown_name(&a, streamer);
            if let Some(why) = cant_launch(&a) {
                return Err(AppError::Invalid(tr!("{name} can't launch: {why}", name = name, why = why)));
            }
            if s.tracker.has_live_client(id) {
                return Err(AppError::Invalid(tr!(
                    "{name} is already running. Untick it or close its client first.",
                    name = name
                )));
            }
            Ok(a)
        })
        .collect()
}

pub(crate) fn cant_launch(a: &AccountSummary) -> Option<String> {
    if a.standing == Standing::Banned {
        return Some(tr!("Roblox banned it."));
    }
    match a.status {
        AccountStatus::Valid => None,
        AccountStatus::Invalid => Some(tr!("its cookie is no longer valid. Sign in to it again.")),
        AccountStatus::Challenged => Some(format!("{}.", crate::instances::unlock_hint())),
        AccountStatus::Unknown => Some(tr!("its sign-in hasn't been checked yet. Check it first.")),
    }
}
