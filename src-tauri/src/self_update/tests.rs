use serde_json::Value;

use super::*;

#[test]
fn versions() {
    for (current, tag, want) in [
        ("0.5.1", "v0.5.2", Some("0.5.2")),
        ("0.5.1", "v0.6.0", Some("0.6.0")),
        ("0.5.1", "v1.0.0", Some("1.0.0")),
        ("0.9.9", "v0.10.0", Some("0.10.0")),
        ("0.6.0-beta.1", "v0.6.0", Some("0.6.0")),
        ("0.5.1", "v0.5.1", None),
        ("0.5.1", "v0.5.0", None),
        ("0.10.0", "v0.9.9", None),
        ("0.6.0", "v0.6.0-beta.2", None),
        ("0.5.1", "v0.7.0-rc.1", None),
        ("0.5.1", "0.6.0", None),
        ("0.5.1", "V0.6.0", None),
        ("0.5.1", "v0.6", None),
        ("0.5.1", "v0.6.0.1", None),
        ("0.5.1", "v0.06.0", None),
        ("0.5.1", "v0.6.0+build", None),
        ("0.5.1", "v 0.6.0", None),
        ("0.5.1", "v0.6.x", None),
        ("0.5.1", "v-1.6.0", None),
        ("0.5.1", "v99999999999.0.0", None),
        ("", "v0.6.0", None),
        ("garbage", "v0.6.0", None),
    ] {
        assert_eq!(newer(current, tag).as_deref(), want, "{current} → {tag}");
    }
    assert!(version_key(CURRENT).is_some(), "this build's own version reads");
}

#[test]
fn qa_versions_order_by_their_number() {
    for (current, version, want) in [
        ("1.7.0", "1.8.0-qa.1", true),
        ("1.8.0-qa.2", "1.8.0-qa.3", true),
        ("1.8.0-qa.9", "1.8.0-qa.10", true),
        ("1.8.0-qa.3", "1.9.0-qa.1", true),
        ("1.8.0-qa.3", "1.8.0-qa.3", false),
        ("1.8.0-qa.3", "1.8.0-qa.2", false),
        ("1.8.0", "1.8.0-qa.4", false),
        ("1.8.1", "1.8.0-qa.9", false),
        ("1.7.0", "1.8.0", false),
        ("1.7.0", "1.8.0-beta.1", false),
        ("1.7.0", "1.8.0-qa.0", false),
        ("1.7.0", "1.8.0-qa.01", false),
        ("1.7.0", "1.8.0-qa.1/../x", false),
        ("1.7.0", "1.8.0-qa.x", false),
        ("1.7.0", "v1.8.0-qa.1", false),
    ] {
        assert_eq!(newer_qa(current, version), want, "{current} → {version}");
    }
    assert_eq!(newer("1.8.0-qa.3", "v1.8.0").as_deref(), Some("1.8.0"), "the release a QA build leads up to");
}

fn qa(version: &str) -> crate::qa::Build {
    crate::qa::Build { version: version.into(), notes: String::new(), size: 10, sha256: "00".repeat(32) }
}

fn stable(version: &str) -> Release {
    Release { version: version.into(), file: asset_name(version), exe: String::new(), sig: String::new() }
}

#[test]
fn offers_the_highest_of_stable_qa_and_the_running_build() {
    let pick = |current, s: Option<&str>, q: Option<&str>| {
        best(current, s.map(stable), q.map(qa)).map(|o| o.version().to_owned())
    };
    assert_eq!(pick("1.7.0", Some("1.7.1"), Some("1.8.0-qa.1")).as_deref(), Some("1.8.0-qa.1"));
    assert_eq!(
        pick("1.8.0-qa.3", Some("1.8.0"), Some("1.8.0-qa.4")).as_deref(),
        Some("1.8.0"),
        "the release beats its QA builds"
    );
    assert_eq!(pick("1.7.0", Some("1.7.1"), None).as_deref(), Some("1.7.1"));
    assert_eq!(pick("1.8.0-qa.3", None, Some("1.8.0-qa.3")), None, "already on it");
    assert_eq!(pick("1.8.0-qa.2", None, Some("1.8.0-qa.3")).as_deref(), Some("1.8.0-qa.3"));
    let mut huge = qa("1.8.0-qa.5");
    huge.size = crate::qa::MAX_INSTALLER + 1;
    assert_eq!(best("1.7.0", None, Some(huge)), None, "bigger than any installer");
}

#[test]
fn qa_builds_are_checked_with_the_qa_key_only() {
    assert_eq!(Offer::Stable(stable("1.7.1")).key(), hex_key(PUBLIC_KEY));
    assert_eq!(Offer::Qa(qa("1.8.0-qa.1")).key(), hex_key(QA_PUBLIC_KEY));
    assert_ne!(hex_key(QA_PUBLIC_KEY), hex_key(PUBLIC_KEY));
    let (key, sig) = (hex_key(QA_PUBLIC_KEY), base64(SIGNATURE).unwrap());
    assert!(!verify(&key, MESSAGE, &sig), "the test key's signature isn't the QA key's");
    let mut sec1 = vec![4u8];
    sec1.extend_from_slice(&key);
    assert!(VerifyingKey::from_sec1_bytes(&sec1).is_ok(), "QA_PUBLIC_KEY is a point on the curve");
}

fn fixture() -> Value {
    let path = format!("{}/../docs/research/fixtures/github-releases-latest.json", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn with_sig(mut v: Value) -> Value {
    let name = asset_name("0.5.1");
    v["assets"][0]["name"] = name.clone().into();
    v["assets"][0]["browser_download_url"] =
        format!("https://github.com/inspectsoftware/RoALT/releases/download/v0.5.1/{name}").into();
    let mut sig = v["assets"][0].clone();
    sig["name"] = format!("{name}.sig").into();
    sig["browser_download_url"] =
        format!("https://github.com/inspectsoftware/RoALT/releases/download/v0.5.1/{name}.sig").into();
    v["assets"].as_array_mut().unwrap().push(sig);
    v
}

fn body(v: &Value) -> Vec<u8> {
    serde_json::to_vec(v).unwrap()
}

#[test]
fn picks_the_signed_installer() {
    let recorded = fixture();
    assert_eq!(pick(&body(&recorded), "0.5.1").unwrap(), None, "same version");
    assert_eq!(pick(&body(&recorded), "0.6.0").unwrap(), None, "older");
    if cfg!(windows) {
        let e = pick(&body(&recorded), "0.5.0").unwrap_err().to_string();
        assert!(e.contains("without a signed installer"), "{e}");
    } else {
        assert_eq!(pick(&body(&recorded), "0.5.0").unwrap(), None, "a release for another system only");
    }

    let name = asset_name("0.5.1");
    let signed = with_sig(recorded);
    assert_eq!(
        pick(&body(&signed), "0.5.0").unwrap(),
        Some(Release {
            version: "0.5.1".into(),
            file: name.clone(),
            exe: format!("https://github.com/inspectsoftware/RoALT/releases/download/v0.5.1/{name}"),
            sig: format!("https://github.com/inspectsoftware/RoALT/releases/download/v0.5.1/{name}.sig"),
        })
    );
    for flag in ["draft", "prerelease"] {
        let mut v = signed.clone();
        v[flag] = true.into();
        assert_eq!(pick(&body(&v), "0.5.0").unwrap(), None, "{flag}");
    }
    let lower_name = name.to_ascii_lowercase();
    for (field, value) in [
        ("name", lower_name.as_str()),
        (
            "browser_download_url",
            "http://github.com/inspectsoftware/RoALT/releases/download/v0.5.1/RoALT-Setup-0.5.1.exe",
        ),
        ("browser_download_url", "https://evil.example/RoALT-Setup-0.5.1.exe"),
        ("browser_download_url", "https://github.com.evil.example/RoALT-Setup-0.5.1.exe"),
        ("browser_download_url", "https://github.com:8443/RoALT-Setup-0.5.1.exe"),
        ("browser_download_url", "https://user@github.com/RoALT-Setup-0.5.1.exe"),
        ("browser_download_url", "https://objects.githubusercontent.com/RoALT-Setup-0.5.1.exe"),
    ] {
        let mut v = signed.clone();
        v["assets"][0][field] = value.into();
        assert!(!matches!(pick(&body(&v), "0.5.0"), Ok(Some(_))), "{field} = {value}");
    }
    assert!(pick(b"<html>", "0.5.0").is_err());
}

#[cfg(not(windows))]
#[test]
fn only_a_writable_folder_can_be_updated() {
    let dir = TempDir::new(TEMP_PREFIX).unwrap();
    assert!(can_write(&dir.0));
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 0, "the probe file is gone");
    assert!(!can_write(&dir.0.join("missing")));
}

#[cfg(target_os = "macos")]
#[test]
fn a_copy_that_was_never_installed_is_recognised() {
    assert!(runs_from_download(Path::new("/Volumes/RoALT/RoALT.app")));
    assert!(runs_from_download(Path::new("/private/var/folders/x/T/AppTranslocation/0-1/d/RoALT.app")));
    assert!(!runs_from_download(Path::new("/Applications/RoALT.app")));
}

#[test]
fn finds_the_sums_on_github_only() {
    let recorded = fixture();
    assert_eq!(
        sums_url(&body(&recorded)).unwrap().as_deref(),
        Some("https://github.com/inspectsoftware/RoALT/releases/download/v0.5.1/SHA256SUMS.txt")
    );
    let i = recorded["assets"].as_array().unwrap().iter().position(|a| a["name"] == SUMS).unwrap();
    for url in [
        "https://objects.githubusercontent.com/SHA256SUMS.txt",
        "http://github.com/SHA256SUMS.txt",
        "https://evil.example/SHA256SUMS.txt",
    ] {
        let mut v = recorded.clone();
        v["assets"][i]["browser_download_url"] = url.into();
        assert_eq!(sums_url(&body(&v)).unwrap(), None, "{url}");
    }
    let mut none = recorded.clone();
    none["assets"].as_array_mut().unwrap().remove(i);
    assert_eq!(sums_url(&body(&none)).unwrap(), None);
    assert!(sums_url(b"<html>").is_err());
}

#[test]
fn reads_the_app_hash_from_the_sums() {
    let h = "ab".repeat(32);
    let sums = format!(
        "{}  RoALT-Setup-1.5.1.exe\n{}  RoALT-Setup-1.5.1.exe.sig\nnothex{}  {APP_EXE}\n{}  {APP_EXE}\n{} *{}\n",
        "cd".repeat(32),
        "ef".repeat(32),
        "0".repeat(58),
        &h[..63],
        h.to_uppercase(),
        APP_EXE.to_ascii_lowercase(),
    );
    assert_eq!(listed_hashes(&sums, APP_EXE), std::slice::from_ref(&h));
    let deb = "12".repeat(32);
    assert_eq!(
        listed_hashes(&format!("{sums}{deb}  {APP_EXE}\n"), APP_EXE),
        [h, deb],
        "each Linux package has its own copy"
    );
    assert!(listed_hashes(&format!("{}  RoALT-Setup-1.5.1.exe\n", "cd".repeat(32)), APP_EXE).is_empty());
    assert!(listed_hashes("", APP_EXE).is_empty());
}

#[test]
fn redirect_hosts() {
    let ok = |u: &str| allowed(&Url::parse(u).unwrap(), &ASSET_HOSTS);
    assert!(ok("https://github.com/a"));
    assert!(ok("https://objects.githubusercontent.com/a?sig=x"));
    assert!(ok("https://release-assets.githubusercontent.com/a"));
    assert!(!ok("http://release-assets.githubusercontent.com/a"));
    assert!(!ok("https://githubusercontent.com/a"));
    assert!(!ok("https://evil.objects.githubusercontent.com/a"));
    assert!(!ok("https://api.github.com/a"));
}

#[test]
fn base64_decodes_strictly() {
    assert_eq!(base64("").unwrap(), b"");
    assert_eq!(base64("Zg==").unwrap(), b"f");
    assert_eq!(base64("Zm8=").unwrap(), b"fo");
    assert_eq!(base64("Zm9v").unwrap(), b"foo");
    assert_eq!(base64(" Zm9vYmFy\r\n").unwrap(), b"foobar");
    assert_eq!(base64("+/+/").unwrap(), [0xfb, 0xff, 0xbf]);
    for bad in ["Zg=", "Zg", "Z===", "Zg==Zg==", "Zm 9v", "Zm-v", "Zm_v", "A=AA"] {
        assert_eq!(base64(bad), None, "{bad:?}");
    }
}

const TEST_KEY: &str = "1bb1dec977d50faa29ab7620751690b318bd88e35f0b2d851d74f6440b34eacdc64b254b1782dede62cfc67f513e25d2f426e29e26e95c23a50d09d981be94e7";
const MESSAGE: &[u8] = b"RoALT-Setup-0.6.0.exe\nRoALT self-update test vector";
const DATA: &[u8] = b"RoALT self-update test vector";
const SIGNATURE: &str = "LB7tyBAyRL8yzNJpASkt8mSei6PK6hRkdGh0YjzcF9UDsTqFmE2x7R9ejg5theR7L4bEFxa8O45e62NRjaySWg==";

fn test_key() -> [u8; 64] {
    let mut k = [0; 64];
    for (i, b) in k.iter_mut().enumerate() {
        *b = u8::from_str_radix(&TEST_KEY[2 * i..2 * i + 2], 16).unwrap();
    }
    k
}

#[test]
fn signatures() {
    let (key, sig) = (test_key(), base64(SIGNATURE).unwrap());
    #[cfg(windows)]
    assert_eq!([signed_prefix(&asset_name("0.6.0")), DATA.to_vec()].concat(), MESSAGE);
    assert!(verify(&key, MESSAGE, &sig));
    assert!(!verify(&key, b"RoALT-Setup-0.6.0.exe\nRoALT self-update test vectoR", &sig), "other data");
    assert!(!verify(&key, DATA, &sig), "without the version");
    let mut flipped = sig.clone();
    flipped[10] ^= 1;
    assert!(!verify(&key, MESSAGE, &flipped), "changed signature");
    assert!(!verify(&key, MESSAGE, &sig[..63]), "short signature");
    assert!(!verify(&key, MESSAGE, &[0; 64]), "zero signature");
    assert!(!verify(&hex_key(PUBLIC_KEY), MESSAGE, &sig), "the release key didn't sign it");
    let mut other = key;
    other[63] ^= 1;
    assert!(!verify(&other, MESSAGE, &sig), "not a point on the curve");
}

#[cfg(windows)]
#[test]
fn the_file_is_checked_as_written_and_stays_locked() {
    use std::fs::OpenOptions;
    let dir = TempDir::new("roalt-update-test-").unwrap();
    let sig = base64(SIGNATURE).unwrap();
    let exe = dir.0.join("setup.exe");
    assert!(
        write_verified(&exe, &asset_name("0.6.0"), DATA, &sig, &hex_key(PUBLIC_KEY)).is_err(),
        "signed by the test key, not the release key"
    );
    assert!(
        write_verified(&exe, &asset_name("0.6.0"), DATA, &sig, &test_key()).is_err(),
        "never over an existing file"
    );
    let renamed = dir.0.join("renamed.exe");
    assert!(
        write_verified(&renamed, &asset_name("0.9.0"), DATA, &sig, &test_key()).is_err(),
        "0.6.0's installer offered as 0.9.0"
    );

    let good = dir.0.join("good.exe");
    let pinned = write_verified(&good, &asset_name("0.6.0"), DATA, &sig, &test_key()).unwrap();
    assert!(OpenOptions::new().write(true).open(&good).is_err(), "no writer while pinned");
    assert!(std::fs::remove_file(&good).is_err(), "no delete while pinned");
    drop(pinned);
    assert!(OpenOptions::new().write(true).open(&good).is_ok());
}

#[test]
fn takes_the_newer_appimage_only_where_it_starts() {
    let names = |glibc| appimage_names("1.8.8", glibc_version(glibc));
    let (new, old) = ("RoALT-1.8.8-linux-x64.AppImage", "RoALT-1.8.8-linux-x86_64.AppImage");
    for glibc in ["2.39", "2.41", "2.39.9000", "3.0"] {
        assert_eq!(names(glibc), [new, old], "{glibc}");
    }
    for glibc in ["2.38", "2.35", "2.4", "2", "", "musl"] {
        assert_eq!(names(glibc), [old], "{glibc}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn falls_back_to_the_appimage_that_is_there() {
    let old = asset_name("0.5.1");
    let both = |unsigned: &str| {
        let mut v = with_sig(fixture());
        let assets = v["assets"].as_array_mut().unwrap();
        let newer: Vec<Value> = assets
            .iter()
            .filter(|a| a["name"].as_str().unwrap().starts_with(&old))
            .map(|a| serde_json::from_str(&a.to_string().replace("x86_64", "x64")).unwrap())
            .collect();
        assets.extend(newer);
        assets.retain(|a| a["name"] != unsigned);
        pick(&body(&v), "0.5.0").unwrap().unwrap().file
    };
    let newer = old.replace("x86_64", "x64");
    let expected = if glibc().unwrap() >= NEW_BUILD_GLIBC { &newer } else { &old };
    assert_eq!(both("nothing"), *expected);
    assert_eq!(both(&format!("{newer}.sig")), old);
}

#[cfg(target_os = "linux")]
#[test]
fn an_appimage_signed_under_another_name_is_refused() {
    let dir = TempDir::new("roalt-update-test-").unwrap();
    let sig = base64(SIGNATURE).unwrap();
    assert!(write_verified(&dir.0.join("a"), "RoALT-Setup-0.6.0.exe", DATA, &sig, &test_key()).is_ok());
    assert!(write_verified(&dir.0.join("b"), "RoALT-0.6.0-linux-x64.AppImage", DATA, &sig, &test_key()).is_err());
}
