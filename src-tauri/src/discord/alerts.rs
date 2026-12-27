use tauri::{AppHandle, Manager};

use super::events::Event;
use super::notify;
use crate::App;
use crate::instances::{Transition, hung, unexpected};
use crate::model::{AccountSummary, BulkProgress, BulkStage, CrashKind, InstanceState, Standing};

pub fn name_of(a: Option<&AccountSummary>, account_id: i64) -> String {
    match a {
        Some(a) => escape(&format!("{} (@{})", a.display_name, a.username)),
        None => tr!("Account {id}", id = account_id),
    }
}

fn escape(s: &str) -> String {
    s.chars().fold(String::with_capacity(s.len()), |mut out, c| {
        if matches!(c, '\\' | '*' | '_' | '~' | '`' | '|' | '>' | '[' | ']' | '@') {
            out.push('\\');
        }
        out.push(c);
        out
    })
}

pub fn change_of(t: &Transition) -> Option<CrashKind> {
    let (b, a) = (&t.before, &t.after);
    if a.state == InstanceState::Exited {
        let by_itself = b.state != InstanceState::Exited && a.note.as_deref() == Some(&*unexpected());
        return (by_itself && b.state != InstanceState::Disconnected).then_some(CrashKind::Crash);
    }
    if a.state == InstanceState::Disconnected && b.state != InstanceState::Disconnected {
        return Some(CrashKind::Disconnect);
    }
    let hung = hung();
    (a.note.as_deref() == Some(&*hung) && b.note.as_deref() != Some(&*hung)).then_some(CrashKind::Hang)
}

pub fn launched(t: &Transition) -> bool {
    let (b, a) = (&t.before, &t.after);
    t.first_game
        && a.state == InstanceState::InGame
        && a.rejoins == 0
        && !matches!(b.state, InstanceState::InGame | InstanceState::Disconnected)
}

pub fn reason_words(reason: &str) -> String {
    use crate::instances::reasons;
    match reasons::advice(reason) {
        Some(a) => a.what,
        None => match reasons::code_of(reason) {
            Some(code) => tr!("error {code}", code = code),
            None => escape(&reason.trim().chars().take(80).collect::<String>()),
        },
    }
}

pub(crate) fn named(app: &AppHandle, account_id: i64) -> Option<String> {
    named_in(&app.state::<App>(), account_id)
}

pub(crate) fn named_in(s: &App, account_id: i64) -> Option<String> {
    let a =
        s.db.effective(account_id).inspect_err(|e| log::debug!("discord: account {account_id} unreadable: {e}")).ok();
    (!a.as_ref().is_some_and(|a| a.discord_muted)).then(|| name_of(a.as_ref(), account_id))
}

pub fn transitions(app: &AppHandle, moved: &[Transition]) {
    let outage = crate::instances::rejoin::outage_since().is_some();
    for t in moved {
        let kind = told(change_of(t), outage);
        let sign_in = t.after.sign_in_problem && !t.before.sign_in_problem;
        if kind.is_none() && !launched(t) && !sign_in {
            continue;
        }
        let Some(name) = named(app, t.after.account_id) else { continue };
        let place_id = t.after.place_id;
        let game = || {
            place_id.and_then(|p| crate::commands::browse::cached_game_name(&app.state::<App>(), p)).map(|g| escape(&g))
        };
        if sign_in && let Some(note) = &t.after.note {
            notify(app, &[t.after.account_id], Event::SignIn { name: name.clone(), note: note.clone() });
        }
        notify(
            app,
            &[t.after.account_id],
            match kind {
                None if launched(t) => Event::Launch { name, place_id, game: game() },
                None => continue,
                Some(CrashKind::Disconnect) => {
                    Event::Disconnect { name, reason: t.reason.as_deref().map(reason_words) }
                }
                Some(CrashKind::Hang) => Event::Hang { name },
                Some(_) => Event::Crash { name, place_id, game: game() },
            },
        );
    }
}

pub(super) fn told(kind: Option<CrashKind>, outage: bool) -> Option<CrashKind> {
    kind.filter(|k| !(outage && *k == CrashKind::Disconnect))
}

pub fn throttled(app: &AppHandle, account_id: i64) {
    if let Some(name) = named(app, account_id) {
        notify(app, &[account_id], Event::Throttled { name });
    }
}

pub fn afk_blocked(app: &AppHandle) {
    notify(app, &[], Event::AfkBlocked);
}

pub fn sign_in(app: &AppHandle, account_id: i64, note: String) {
    if let Some(name) = named(app, account_id) {
        notify(app, &[account_id], Event::SignIn { name, note });
    }
}

pub fn standing(app: &AppHandle, account_id: i64, standing: Standing, until: Option<i64>) {
    if let Some(name) = named(app, account_id) {
        let note = match (standing, until) {
            (Standing::Banned, Some(ms)) => {
                tr!("Roblox banned this account until {date}", date = format!("<t:{}:f>", ms / 1000))
            }
            (Standing::Banned, None) => tr!("Roblox banned this account"),
            _ => tr!("Roblox warned this account. Open it on roblox.com to go on"),
        };
        notify(app, &[account_id], Event::SignIn { name, note });
    }
}

pub fn batch_done(app: &AppHandle, p: &BulkProgress) {
    let count = |f: fn(&BulkStage) -> bool| p.items.iter().filter(|i| f(&i.stage)).count();
    notify(
        app,
        &[],
        Event::BatchDone {
            total: p.items.len(),
            in_game: count(|s| *s == BulkStage::InGame),
            done: count(|s| matches!(s, BulkStage::AtHome | BulkStage::Done)),
            failed: count(|s| matches!(s, BulkStage::Failed { .. })),
        },
    );
}
