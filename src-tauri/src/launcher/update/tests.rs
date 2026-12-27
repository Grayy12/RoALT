use super::*;
use crate::model::MultiHealth;

#[test]
fn version_names() {
    assert!(is_version("version-9ac8595712b447a7"));
    for bad in [
        "",
        "version-",
        "version-9ac8595712b447a",
        "version-9ac8595712b447a77",
        "version-9AC8595712B447A7",
        "version-9ac8595712b447g7",
        "Version-9ac8595712b447a7",
        "version-9ac8595712b447a7/../x",
        " version-9ac8595712b447a7",
    ] {
        assert!(!is_version(bad), "{bad:?}");
    }
    #[cfg(windows)]
    assert_eq!(
        installer_url("version-9ac8595712b447a7").as_deref(),
        Some("https://setup.rbxcdn.com/version-9ac8595712b447a7-RobloxPlayerInstaller.exe")
    );
    #[cfg(target_os = "macos")]
    assert!(
        installer_url("version-9ac8595712b447a7")
            .is_some_and(|u| u.ends_with("version-9ac8595712b447a7-RobloxPlayer.zip"))
    );
    assert_eq!(installer_url("version-x?y"), None);
    let numeric = cfg!(target_os = "macos");
    assert_eq!(is_live_version("0.751.0.7511587"), numeric);
    assert_eq!(is_live_version("version-9ac8595712b447a7"), !numeric);
    assert!(["", "0.751.0", "0.751..7511587", "0.751.0.75/../1"].iter().all(|bad| !is_live_version(bad)));
}

#[cfg(windows)]
#[test]
fn version_folders() {
    let v = |p: &str| installed_version(Path::new(p));
    let own = r"C:\Users\you\AppData\Local\Roblox\Versions\version-9ac8595712b447a7\RobloxPlayerBeta.exe";
    assert_eq!(v(own).as_deref(), Some("version-9ac8595712b447a7"));
    assert_eq!(
        v(r"D:\R\VERSIONS\Version-9AC8595712B447A7\RobloxPlayerBeta.exe").as_deref(),
        Some("version-9ac8595712b447a7")
    );
    assert_eq!(v(r"C:\Users\you\AppData\Local\Bloxstrap\Bloxstrap.exe"), None);
    assert_eq!(v(r"C:\Roblox\Other\version-9ac8595712b447a7\RobloxPlayerBeta.exe"), None);
    assert_eq!(v(r"C:\Roblox\Versions\version-xyz\RobloxPlayerBeta.exe"), None);
    assert_eq!(v("RobloxPlayerBeta.exe"), None);
}

fn roblox(version: Option<&str>, latest: Option<&str>, bootstrapper: bool) -> RobloxClient {
    RobloxClient {
        path: Some(r"C:\x\RobloxPlayerBeta.exe".into()),
        bootstrapper,
        bootstrapper_name: None,
        bootstrappers: Vec::new(),
        version: version.map(Into::into),
        latest: latest.map(Into::into),
        outdated: outdated(version, latest),
        build: version.map(Into::into),
        multi: MultiHealth::Untested,
    }
}

#[test]
fn launches_production_unless_a_bootstrapper_manages_it_or_the_version_is_unknown() {
    let found =
        client::ClientExe { path: PathBuf::from(r"C:\R\version-test\RobloxPlayerBeta.exe"), bootstrapper: false };
    let prod = PathBuf::from(r"C:\R\version-live\RobloxPlayerBeta.exe");
    let there = |v: &str| (v == "version-live").then(|| prod.clone());
    let (exe, production) = launch_choice(found.clone(), false, Some("version-live"), there);
    assert_eq!((exe.path, production), (prod.clone(), true));
    assert_eq!(
        launch_choice(found.clone(), false, Some("version-new"), there),
        (found.clone(), true),
        "missing: the client updates itself"
    );
    assert_eq!(launch_choice(found.clone(), false, None, there), (found.clone(), false), "unknown: as before");
    assert_eq!(launch_choice(found.clone(), true, Some("version-live"), there), (found, false), "a bootstrapper's own");
}

#[test]
fn holds_a_launch_only_when_a_bootstrapper_would_close_clients() {
    let (a, b) = ("version-aaaaaaaaaaaaaaaa", "version-bbbbbbbbbbbbbbbb");
    let c = "version-cccccccccccccccc";
    assert!(bootstrapper_would_close(Some(a), &[Some(b), None], 1));
    assert!(!bootstrapper_would_close(Some(a), &[Some(b), None], 0), "nothing to close");
    assert!(!bootstrapper_would_close(Some(a), &[Some(a), None], 3), "up to date");
    assert!(!bootstrapper_would_close(None, &[Some(b), None], 3), "unknown");
    assert!(!bootstrapper_would_close(Some(a), &[None, None], 3), "unknown");
    assert!(!bootstrapper_would_close(Some(a), &[Some(a), Some(c)], 3), "up to date on production");
    assert!(!bootstrapper_would_close(Some(c), &[Some(a), Some(c)], 3), "up to date on the channel");
    assert!(bootstrapper_would_close(Some(b), &[Some(a), Some(c)], 3), "behind both");
}

#[test]
fn a_probe_in_a_game_on_an_old_build_means_not_rolled_out() {
    let (old, live) = (Some("version-aaaaaaaaaaaaaaaa".to_owned()), "version-bbbbbbbbbbbbbbbb");
    let probe = |asked: &str, now: Option<String>, in_game| (asked.to_owned(), now, in_game);
    assert!(not_rolled_out(live, &[probe(live, old.clone(), true)]), "asked for it, got into a game, not updated");
    assert!(!not_rolled_out(live, &[probe(live, old.clone(), false)]), "not in a game yet: may still be updating");
    assert!(
        !not_rolled_out(live, &[probe("version-cccccccccccccccc", old.clone(), true)]),
        "asked for another live version"
    );
    assert!(!not_rolled_out(live, &[probe(live, None, true)]), "version unknown");
    assert!(!not_rolled_out(live, &[probe(live, Some(live.to_owned()), true)]), "it did update");
    assert!(!not_rolled_out(live, &[]));
    assert!(not_rolled_out(live, &[probe(live, None, true), probe(live, old, true)]), "any one is enough");
}

#[cfg(windows)]
#[test]
fn a_custom_install_folder_counts() {
    let exe = Path::new(r"D:\Games\Roblox\Versions\version-aaaaaaaaaaaaaaaa\RobloxPlayerBeta.exe");
    assert_eq!(client::versions_dir_of(exe), Some(PathBuf::from(r"D:\Games\Roblox\Versions")));
    assert_eq!(client::versions_dir_of(Path::new(r"C:\Bloxstrap\Bloxstrap.exe")), None);
}

#[test]
fn outdated_and_auto_update_gate() {
    let (a, b) = ("version-aaaaaaaaaaaaaaaa", "version-bbbbbbbbbbbbbbbb");
    assert!(outdated(Some(a), Some(b)));
    assert!(!outdated(Some(a), Some(a)));
    assert!(!outdated(None, Some(b)), "unknown install: not outdated");
    assert!(!outdated(Some(a), None), "not checked yet");

    let old = roblox(Some(a), Some(b), false);
    assert!(may_auto_update(true, &old, 0, false));
    assert!(!may_auto_update(false, &old, 0, false), "off");
    assert!(!may_auto_update(true, &old, 1, false), "a client runs");
    assert!(!may_auto_update(true, &old, 0, true), "a launch, batch or install runs");
    assert!(!may_auto_update(true, &roblox(Some(a), Some(a), false), 0, false), "up to date");
    assert!(!may_auto_update(true, &RobloxClient { bootstrapper: true, ..old.clone() }, 0, false), "bootstrapper");
    assert!(!may_auto_update(true, &RobloxClient { path: None, ..old }, 0, false), "not installed");
}

#[test]
fn restarts_the_fleet_only_when_every_gate_passes() {
    let (a, b) = ("version-aaaaaaaaaaaaaaaa", "version-bbbbbbbbbbbbbbbb");
    let old = roblox(Some(a), Some(b), false);
    assert!(may_restart_fleet(true, &old, 2, 2, 0, true, false, false));
    assert!(!may_restart_fleet(false, &old, 2, 2, 0, true, false, false), "off");
    assert!(
        !may_restart_fleet(true, &RobloxClient { bootstrapper: true, ..old.clone() }, 2, 2, 0, true, false, false),
        "bootstrapper"
    );
    assert!(
        !may_restart_fleet(true, &RobloxClient { path: None, ..old.clone() }, 2, 2, 0, true, false, false),
        "not installed"
    );
    assert!(!may_restart_fleet(true, &old, 2, 3, 0, true, false, false), "a Roblox process RoALT doesn't track");
    assert!(!may_restart_fleet(true, &old, 0, 0, 0, true, false, false), "nothing to restart");
    assert!(!may_restart_fleet(true, &old, 2, 2, 1, true, false, false), "a client is loading");
    assert!(!may_restart_fleet(true, &old, 2, 2, 0, false, false, false), "the user is here");
    assert!(!may_restart_fleet(true, &old, 2, 2, 0, true, true, false), "busy");
    assert!(!may_restart_fleet(true, &old, 2, 2, 0, true, false, true), "already tried for this version");
}

#[test]
fn the_fleet_plan_takes_each_live_account_once_at_its_newest_client() {
    let inst = |id: &str, account_id, started_at, state, place_id, fps_cap| Instance {
        id: id.into(),
        account_id,
        started_at,
        state,
        target: LaunchTarget::Place { place_id, launch_data: None },
        fps_cap,
        ..Instance::sample()
    };
    let list = [
        inst("a", 1, 10, InstanceState::Disconnected, 100, Some(30)),
        inst("b", 2, 20, InstanceState::Exited, 200, None),
        inst("c", 1, 30, InstanceState::InGame, 101, Some(60)),
        inst("d", 3, 40, InstanceState::InGame, 300, None),
    ];
    assert_eq!(
        fleet_plan(&list),
        [
            (1, LaunchTarget::Place { place_id: 101, launch_data: None }, Some(60)),
            (3, LaunchTarget::Place { place_id: 300, launch_data: None }, None)
        ]
    );
}

#[cfg(windows)]
#[test]
fn run_waits_for_a_write_locked_program() {
    use std::fs::OpenOptions;
    let system = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    let dir = TempDir::new("roalt-install-").unwrap();
    let exe = dir.0.join("ping-copy.exe");
    std::fs::copy(system.join(r"System32\PING.EXE"), &exe).unwrap();
    let pinned = crate::platform::open_pinned_read(&exe).unwrap();
    assert!(OpenOptions::new().write(true).open(&exe).is_err(), "no writer while pinned");
    assert_eq!(run(&exe, Duration::from_secs(30)).unwrap(), Some(1));
    drop(pinned);
    let path = dir.0.clone();
    drop(dir);
    assert!(!path.exists());
    assert!(run(&path.join("missing.exe"), Duration::from_secs(1)).is_err());
}
