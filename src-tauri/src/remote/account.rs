use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};
use ts_rs::TS;

use crate::App;
use crate::commands;
use crate::error::Result;
use crate::model::{AccountPatch, AccountSummary, Settings};
use crate::performance::{Profile, mute_for};
use crate::storage::{group_mute, with_group_defaults};

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum RemoteChoice {
    SameAsPc,
    On,
    Off,
}

impl From<Option<bool>> for RemoteChoice {
    fn from(own: Option<bool>) -> Self {
        match own {
            None => Self::SameAsPc,
            Some(true) => Self::On,
            Some(false) => Self::Off,
        }
    }
}

impl From<RemoteChoice> for Option<bool> {
    fn from(choice: RemoteChoice) -> Self {
        match choice {
            RemoteChoice::SameAsPc => None,
            RemoteChoice::On => Some(true),
            RemoteChoice::Off => Some(false),
        }
    }
}

#[derive(Serialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RemoteProfileSwitch {
    pub own: RemoteChoice,
    pub pc: bool,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RemoteAccountSettings {
    pub account_id: i64,
    pub fps_cap: Option<u32>,
    pub inherited_fps_cap: Option<u32>,
    pub full_quality: bool,
    pub group_full_quality: bool,
    pub main: bool,
    pub rejoin_same_server: bool,
    pub group_rejoin_same_server: bool,
    pub anti_afk: bool,
    pub low_graphics: RemoteProfileSwitch,
    pub lighter_rendering: RemoteProfileSwitch,
    pub mute_on_launch: RemoteProfileSwitch,
    pub minimize_on_launch: RemoteProfileSwitch,
}

#[derive(Deserialize, TS, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
#[ts(export)]
pub struct RemoteAccountPatch {
    #[ts(optional)]
    pub fps_cap: Option<u32>,
    #[ts(optional)]
    pub full_quality: Option<bool>,
    #[ts(optional)]
    pub main: Option<bool>,
    #[ts(optional)]
    pub rejoin_same_server: Option<bool>,
    #[ts(optional)]
    pub anti_afk: Option<bool>,
    #[ts(optional)]
    pub low_graphics: Option<RemoteChoice>,
    #[ts(optional)]
    pub lighter_rendering: Option<RemoteChoice>,
    #[ts(optional)]
    pub mute_on_launch: Option<RemoteChoice>,
    #[ts(optional)]
    pub minimize_on_launch: Option<RemoteChoice>,
}

impl RemoteAccountPatch {
    fn profile(&self, before: Option<Profile>) -> Option<Profile> {
        let switches = [self.low_graphics, self.lighter_rendering, self.mute_on_launch, self.minimize_on_launch];
        switches.iter().any(Option::is_some).then(|| {
            let mut p = before.unwrap_or_default();
            let set = |own: &mut Option<bool>, sent: Option<RemoteChoice>| {
                if let Some(choice) = sent {
                    *own = choice.into();
                }
            };
            set(&mut p.low_graphics, self.low_graphics);
            set(&mut p.lighter_rendering, self.lighter_rendering);
            set(&mut p.mute_on_launch, self.mute_on_launch);
            set(&mut p.minimize_on_launch, self.minimize_on_launch);
            p
        })
    }

    fn for_account(&self, own: &AccountSummary) -> Option<AccountPatch> {
        let patch = AccountPatch {
            fps_cap: self.fps_cap,
            full_quality: self.full_quality,
            main: self.main,
            rejoin_same_server: self.rejoin_same_server,
            profile: self.profile(own.profile.clone()),
            ..AccountPatch::default()
        };
        let changes = Self { anti_afk: None, ..self.clone() } != Self::default();
        changes.then_some(patch)
    }
}

fn shown(
    own: &AccountSummary,
    inherited: &AccountSummary,
    group_mute: Option<bool>,
    v: &Settings,
) -> RemoteAccountSettings {
    let profile = own.profile.clone().unwrap_or_default();
    let switch = |mine: Option<bool>, pc: bool| RemoteProfileSwitch { own: mine.into(), pc };
    RemoteAccountSettings {
        account_id: own.id,
        fps_cap: own.fps_cap,
        inherited_fps_cap: profile.fps_cap.or(inherited.fps_cap).or(Some(v.fps_cap)).filter(|&f| f > 0),
        full_quality: own.full_quality,
        group_full_quality: inherited.full_quality,
        main: own.main,
        rejoin_same_server: own.rejoin_same_server,
        group_rejoin_same_server: inherited.rejoin_same_server,
        anti_afk: inherited.client_limits.unwrap_or_default().anti_afk,
        low_graphics: switch(profile.low_graphics, v.low_graphics),
        lighter_rendering: switch(profile.lighter_rendering, v.lighter_rendering),
        mute_on_launch: switch(profile.mute_on_launch, mute_for(v, None, group_mute, None, own.main)),
        minimize_on_launch: switch(profile.minimize_on_launch, v.minimize_on_launch),
    }
}

pub fn settings(s: &App, id: i64) -> Result<RemoteAccountSettings> {
    let own = s.db.account(id)?;
    let bare = AccountSummary { fps_cap: None, full_quality: false, rejoin_same_server: false, ..own.clone() };
    let groups = s.db.groups()?;
    Ok(shown(&own, &with_group_defaults(bare, &groups), group_mute(&own, &groups), &s.db.settings()?))
}

pub fn change(app: &AppHandle, id: i64, patch: &RemoteAccountPatch) -> Result<RemoteAccountSettings> {
    let s = app.state::<App>();
    commands::unlocked(&s)?;
    if let Some(changes) = patch.for_account(&s.db.account(id)?) {
        commands::accounts::account_update(app.clone(), app.state::<App>(), id, changes)?;
    }
    if let Some(on) = patch.anti_afk {
        commands::limits::accounts_set_anti_afk(app.clone(), app.state::<App>(), vec![id], on)?;
    }
    settings(&s, id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Group, GroupDefaults};
    use crate::remote::protocol::tests::account;

    #[test]
    fn a_patch_with_anything_else_in_it_is_refused() {
        let parse = |json: serde_json::Value| serde_json::from_value::<RemoteAccountPatch>(json);
        for forbidden in
            ["launchArgs", "customFlags", "notes", "groupIds", "cookie", "alias", "allowDisconnect", "nope"]
        {
            assert!(parse(serde_json::json!({ "fullQuality": true, forbidden: "x" })).is_err(), "{forbidden}");
        }
        assert!(
            parse(serde_json::json!({ "fpsCap": -1 })).is_err()
                && parse(serde_json::json!({ "lowGraphics": "maybe" })).is_err()
        );
        assert_eq!(
            parse(serde_json::json!({ "lowGraphics": "sameAsPc" })).unwrap().low_graphics,
            Some(RemoteChoice::SameAsPc)
        );
    }

    #[test]
    fn only_the_sent_fields_change_and_the_rest_of_the_profile_stays() {
        let own = AccountSummary {
            profile: Some(Profile {
                micro_width: Some(200),
                low_graphics: Some(true),
                mute_on_launch: Some(true),
                ..Profile::default()
            }),
            ..account(1, "")
        };
        let patch = RemoteAccountPatch {
            full_quality: Some(true),
            low_graphics: Some(RemoteChoice::SameAsPc),
            minimize_on_launch: Some(RemoteChoice::Off),
            ..Default::default()
        };
        let sent = patch.for_account(&own).unwrap();
        assert_eq!(
            sent.profile,
            Some(Profile {
                micro_width: Some(200),
                mute_on_launch: Some(true),
                minimize_on_launch: Some(false),
                ..Profile::default()
            })
        );
        assert_eq!(
            (sent.full_quality, sent.fps_cap, sent.main, sent.rejoin_same_server),
            (Some(true), None, None, None)
        );
        assert!(
            sent.launch_args.is_none()
                && sent.custom_flags.is_none()
                && sent.notes.is_none()
                && sent.group_ids.is_none()
        );
        let fps = RemoteAccountPatch { fps_cap: Some(30), ..Default::default() }.for_account(&own).unwrap();
        assert_eq!((fps.fps_cap, fps.profile), (Some(30), None));
        assert!(RemoteAccountPatch { anti_afk: Some(false), ..Default::default() }.for_account(&own).is_none());
    }

    #[test]
    fn what_a_group_or_the_pc_decides_is_told_apart_from_the_accounts_own_choice() {
        let own = account(1, "");
        let group = Group {
            id: 1,
            name: "g".into(),
            color: None,
            sort_order: 0,
            defaults: GroupDefaults { full_quality: Some(true), fps_cap: Some(20), ..Default::default() },
        };
        let v = Settings { low_graphics: true, ..Settings::default() };
        let seen = shown(&own, &with_group_defaults(own.clone(), &[group]), None, &v);
        assert_eq!((seen.full_quality, seen.group_full_quality, seen.group_rejoin_same_server), (false, true, false));
        assert_eq!((seen.fps_cap, seen.inherited_fps_cap, seen.anti_afk), (None, Some(20), true));
        assert_eq!(seen.low_graphics, RemoteProfileSwitch { own: RemoteChoice::SameAsPc, pc: true });

        let muting = Settings { mute_on_launch: true, ..Settings::default() };
        let main = AccountSummary { main: true, ..own.clone() };
        let muted = |a: &AccountSummary, group| shown(a, a, group, &muting).mute_on_launch.pc;
        assert_eq!(
            (muted(&own, None), muted(&main, None), muted(&main, Some(true)), muted(&own, Some(false))),
            (true, false, true, false)
        );
    }
}
