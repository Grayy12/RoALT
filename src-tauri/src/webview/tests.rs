use super::*;

fn cookie(name: &str, value: &str, domain: &str) -> Cookie<'static> {
    Cookie::build((name.to_owned(), value.to_owned())).domain(domain.to_owned()).build()
}

fn picked(cookies: Vec<Cookie<'static>>) -> Option<String> {
    pick_roblosecurity(cookies).map(|s| s.expose().to_owned())
}

#[test]
fn profiles_left_open_are_swept() {
    let d = std::env::temp_dir().join(format!("roalt-sweep-{}", uuid::Uuid::new_v4()));
    let (left, clean) = (session_profile(&d, 1), session_profile(&d, 2));
    mark_open(&left);
    mark_open(&clean);
    mark_closed(&clean);
    mark_open(&login_profile(&d));
    sweep_dirty_profiles(&d);
    assert!(!left.exists() && !login_profile(&d).exists(), "left-open profiles deleted");
    assert!(clean.exists() && !clean.join(OPEN_MARK).exists(), "a clean profile stays");
    assert!(remove_profile(&d) && remove_profile(&d), "a missing folder counts as removed");
}

#[cfg(windows)]
#[test]
fn a_profile_left_behind_stays_marked() {
    use std::os::windows::fs::OpenOptionsExt;
    let d = std::env::temp_dir().join(format!("roalt-held-{}", uuid::Uuid::new_v4()));
    let p = session_profile(&d, 1);
    mark_open(&p);
    let held = std::fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .share_mode(0)
        .open(p.join("Cookies"))
        .unwrap();
    assert!(!remove_profile(&p), "a held file keeps the folder");
    assert!(p.join(OPEN_MARK).exists(), "and its mark, for the next sweep");
    drop(held);
    assert!(remove_profile(&d));
}

#[test]
fn profiles_of_removed_accounts_are_swept() {
    let d = std::env::temp_dir().join(format!("roalt-orphan-{}", uuid::Uuid::new_v4()));
    let (kept, gone) = (session_profile(&d, 1), session_profile(&d, 2));
    std::fs::create_dir_all(&kept).unwrap();
    std::fs::create_dir_all(&gone).unwrap();
    sweep_orphan_profiles(&d, &[1]);
    assert!(kept.exists() && !gone.exists());
    assert!(remove_profile(&d));
}

#[test]
fn sign_in_providers_by_domain() {
    assert!(
        is_sign_in_provider(".google.com")
            && is_sign_in_provider("accounts.google.com")
            && is_sign_in_provider("appleid.apple.com")
    );
    assert!(!is_sign_in_provider("roblox.com") && !is_sign_in_provider("notgoogle.com"));
}

#[test]
fn profiles_are_kept_outside_the_swept_folder() {
    let d = Path::new("D");
    assert_eq!(login_profile(d), d.join("webview-login"));
    assert_eq!(session_profile(d, 7), d.join("webview-sessions").join("7"));
    assert!(!login_profile(d).starts_with(d.join(TMP_DIR)) && !session_profile(d, 7).starts_with(d.join(TMP_DIR)));
}

#[test]
fn picks_only_a_non_empty_roblox_cookie() {
    let jar = vec![
        cookie(".ROBLOSECURITY", "fake", "evil.com"),
        cookie(".ROBLOSECURITY", "", ".roblox.com"),
        cookie("GuestData", "guest", ".roblox.com"),
        cookie(".ROBLOSECURITY", "good", ".roblox.com"),
    ];
    assert_eq!(picked(jar), Some("good".into()));
    assert_eq!(picked(vec![cookie(".ROBLOSECURITY", "w", "www.roblox.com")]), Some("w".into()));
    assert_eq!(picked(vec![cookie(".ROBLOSECURITY", "x", "notroblox.com")]), None);
    assert_eq!(picked(vec![cookie(".ROBLOSECURITY", "x", "roblox.com.evil.com")]), None);
    assert_eq!(picked(vec![Cookie::new(".ROBLOSECURITY", "no-domain")]), None);
    assert_eq!(picked(vec![cookie(".roblosecurity", "x", "roblox.com")]), None);
    assert_eq!(picked(vec![]), None);
}

#[test]
fn roblox_windows_stay_on_roblox() {
    let go = |u: &str| allowed_uri(u, false);
    for u in ["about:blank", "https://www.roblox.com/home", "https://roblox.com/"] {
        assert!(go(u), "{u}");
    }
    for u in ["https://appleid.apple.com/x", "https://accounts.google.com/", "https://Accounts.Google.com/o"] {
        assert!(!go(u) && allowed_uri(u, true), "{u}");
    }
    for u in [
        "https://sites.google.com/x",
        "https://www.apple.com/",
        "https://mail.google.com/",
        "https://google.com/",
        "http://accounts.google.com/",
    ] {
        assert!(!allowed_uri(u, true), "{u}");
    }
    for u in [
        "http://www.roblox.com/",
        "http://tauri.localhost/",
        "https://tauri.localhost/",
        "http://x:y@tauri.localhost:1234/",
        "https://evil.com/",
        "https://roblox.com.evil.com/",
        "https://x@www.roblox.com/",
        "https://www.roblox.com:8443/",
        "file:///C:/x",
        "http://xn--a.localhost:1/",
        "https://create.roblox.com/dashboard/creations",
        "https://www.roblox.com/develop",
        "https://www.roblox.com/create/x",
        "https://roblox.com/build",
    ] {
        assert!(!go(u), "{u}");
    }
    assert!(
        go("https://www.roblox.com/developer-terms") && go("https://www.roblox.com/creators"),
        "only Create's own pages"
    );
}

#[test]
fn session_helpers() {
    assert_eq!(*wide("aZ_9"), [97, 90, 95, 57, 0]);
    assert_eq!(*wide(""), [0]);
    assert_eq!(parse_url("https://www.roblox.com/home").unwrap().host_str(), Some("www.roblox.com"));
    assert!(parse_url("about:blank").is_ok());
}

#[test]
fn fill_script_escapes_what_it_puts_in() {
    let s = fill_script("bob", "p\"a\\s</script>\n'x");
    assert!(s.contains(r#"const user = "bob", pass = "p\"a\\s</script>\n'x";"#), "{}", *s);
    assert!(s.contains(r#"location.hostname !== "www.roblox.com""#) && s.contains("window.top !== window"));
    assert!(!s.contains("login-button"), "never presses Log In");
    let only_name = fill_script("bob", "");
    assert!(only_name.contains(r#"pass = "";"#) && only_name.contains("if (pass && !p.value)"), "{}", *only_name);
}

#[test]
fn sweep_removes_leftover_profiles() {
    let root = std::env::temp_dir().join(format!("roalt-sweep-{}", uuid::Uuid::new_v4()));
    let tmp = root.join(TMP_DIR);
    std::fs::create_dir_all(tmp.join("a").join("EBWebView")).unwrap();
    std::fs::write(tmp.join("a").join("EBWebView").join("Cookies"), b"x").unwrap();
    std::fs::create_dir_all(tmp.join("b")).unwrap();
    std::fs::write(tmp.join("stray.tmp"), b"x").unwrap();
    sweep_temp_profiles(&root);
    assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0);
    sweep_temp_profiles(&root.join("missing"));
    std::fs::remove_dir_all(&root).unwrap();
}

#[test]
fn clears_webview2_overrides() {
    for name in WEBVIEW2_VARS {
        unsafe { std::env::set_var(name, "x") };
    }
    clear_webview2_env();
    assert!(WEBVIEW2_VARS.iter().all(|n| std::env::var_os(n).is_none()));
}
