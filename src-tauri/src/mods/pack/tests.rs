use super::*;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n0000";
const OGG: &[u8] = b"OggS\0\x02000000";

#[test]
fn paths() {
    assert_eq!(checked_path("content/sky/sky512_bk.tex"), Ok("content/sky/sky512_bk.tex".into()));
    assert_eq!(
        checked_path("Content\\textures\\Cursors\\KeyboardMouse\\ArrowCursor.png"),
        Ok("content/textures/Cursors/KeyboardMouse/ArrowCursor.png".into())
    );
    assert_eq!(checked_path("platformcontent/pc/textures/x.dds"), Ok("PlatformContent/pc/textures/x.dds".into()));
    assert_eq!(checked_path("content/fonts/families/Arial.json"), Ok("content/fonts/families/Arial.json".into()));
    for (bad, why) in [
        ("RobloxPlayerBeta.exe", Refused::Outside),
        ("ssl/cacert.pem", Refused::Outside),
        ("shaders/x.pack", Refused::Outside),
        ("ClientSettings/ClientAppSettings.json", Refused::Outside),
        ("content", Refused::Outside),
        ("content/../ssl/x.png", Refused::Name),
        ("content\\..\\..\\x.png", Refused::Name),
        ("content/./x.png", Refused::Name),
        ("content//x.png", Refused::Name),
        ("content/configs/UNIVER~1/x.png", Refused::Name),
        ("content/sky/nul.png", Refused::Name),
        ("content/sky/COM1.ogg", Refused::Name),
        ("content/sky/x.png.", Refused::Name),
        ("content/sky/x.png ", Refused::Name),
        ("content/sky/nul .png", Refused::Name),
        ("content/sky/LPT1  .ogg", Refused::Name),
        ("content/sky/x.png:evil", Refused::Name),
        ("content/sky/ä.png", Refused::Name),
        ("C:/content/x.png", Refused::Outside),
        ("/content/x.png", Refused::Outside),
        ("content/x.lua", Refused::Type),
        ("content/x.js", Refused::Type),
        ("content/x.rbxm", Refused::Type),
        ("ExtraContent/x.rbxmx", Refused::Type),
        ("content/x.rbxl", Refused::Type),
        ("ExtraContent/translations/CoreScriptLocalization.csv", Refused::Type),
        ("content/configs/UniversalAppPatchConfig/UniversalAppPatchConfig.json", Refused::Type),
        ("PlatformContent/pc/terrain/materials.json", Refused::Type),
        ("content/noext", Refused::Type),
    ] {
        assert_eq!(checked_path(bad), Err(why), "{bad}");
    }
    assert_eq!(checked_path(&format!("content/{}.png", "a".repeat(140))), Err(Refused::Name));
}

#[test]
fn magic() {
    assert!(magic_ok(Kind::Image, PNG));
    assert!(magic_ok(Kind::Image, b"DDS |\0\0\0"));
    assert!(!magic_ok(Kind::Image, b"<roblox!\x89\xff\x0d\x0a"));
    assert!(
        magic_ok(Kind::Sound, OGG)
            && magic_ok(Kind::Sound, b"ID3\x03")
            && magic_ok(Kind::Sound, b"RIFF\0\0\0\0WAVEfmt ")
    );
    assert!(!magic_ok(Kind::Sound, b"RIFF\0\0\0\0AVI "));
    assert!(magic_ok(Kind::Mesh, b"version 2.00\n"));
    assert!(magic_ok(Kind::Font, b"OTTO\0\x10"));
    assert!(family_ok(br#"{"name":"A","faces":[{"name":"Regular","assetId":"rbxasset://fonts/A.ttf"}]}"#));
    assert!(!family_ok(br#"{"faces":[{"assetId":"rbxasset://models/UniversalApp/UniversalApp.rbxm"}]}"#));
    assert!(!family_ok(br#"{"faces":[{"assetId":"rbxasset://fonts/../models/x.rbxm"}]}"#));
    assert!(!family_ok(br#"{"faces":[{"assetId":5}]}"#));
}

#[test]
fn wrapper_folder() {
    let n = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(
        wrapper(&n(&["Night Sky/", "Night Sky/content/sky/a.tex", "Night Sky/mod.json"])),
        Some("Night Sky".into())
    );
    assert_eq!(wrapper(&n(&["content/sky/a.tex", "content/sky/b.tex"])), None);
    assert_eq!(wrapper(&n(&["a/content/x.png", "b/content/y.png"])), None);
    assert_eq!(wrapper(&n(&["mod.json", "content/x.png"])), None);
}

fn zip_with(path: &Path, entries: &[(&str, &[u8])]) {
    let mut w = zip::ZipWriter::new(File::create(path).unwrap());
    let opts = zip::write::SimpleFileOptions::default();
    for (name, bytes) in entries {
        w.start_file(*name, opts).unwrap();
        w.write_all(bytes).unwrap();
    }
    w.finish().unwrap();
}

fn temp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("roalt-pack-{tag}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn unzip_keeps_only_content() {
    let d = temp("unzip");
    let z = d.join("pack.zip");
    zip_with(
        &z,
        &[
            ("Pack/mod.json", br#"{"name":"Night\u0007 Sky","author":"me","extra":1}"#),
            ("Pack/content/sky/a.png", PNG),
            ("Pack/Content/Sky/A.PNG", PNG),
            ("Pack/content/sounds/oof.ogg", OGG),
            ("Pack/content/sky/fake.png", b"<roblox!\x89\xff\x0d\x0a\x1a\x0a\0\0"),
            ("Pack/RobloxPlayerBeta.exe", b"MZ"),
            ("Pack/ssl/cacert.pem", b"-----"),
            ("Pack/content/x.lua", b"print(1)"),
            ("Pack/content/configs/x.json", b"{}"),
        ],
    );
    let out = d.join("out");
    std::fs::create_dir(&out).unwrap();
    let got = unzip(&z, &out).unwrap();
    assert_eq!((got.files, got.skipped), (2, 6));
    assert_eq!(got.meta, Meta { name: "Night Sky".into(), author: "me".into(), ..Meta::default() });
    let mut files = files_in(&out, MAX_FILES).unwrap();
    files.sort();
    assert_eq!(files, ["content/sky/a.png", "content/sounds/oof.ogg"]);
    assert!(files.iter().all(|f| still_ok(&out, f)));
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn zip_round_trip() {
    let d = temp("round");
    let src = d.join("src");
    for (rel, bytes) in [("content/sky/a.png", PNG), ("content/sounds/oof.ogg", OGG)] {
        let p = under(&src, rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }
    let meta = Meta { name: "Sky".into(), ..Meta::default() };
    let z = d.join("Sky.zip");
    zip_to(&src, &meta, &z).unwrap();
    let back = d.join("back");
    std::fs::create_dir(&back).unwrap();
    let got = unzip(&z, &back).unwrap();
    assert_eq!((got.files, got.skipped, got.meta.name.as_str()), (2, 0, "Sky"));
    assert_eq!(std::fs::read(under(&back, "content/sky/a.png")).unwrap(), PNG);
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn unzip_refuses_bombs_and_links() {
    let d = temp("bomb");
    let mut budget = 100;
    let big = [PNG, &[0u8; 200][..]].concat();
    assert!(matches!(
        take(&mut &big[..], "content/sky/big.png", &d.join("big.png"), &mut budget),
        Err(AppError::Invalid(_))
    ));
    let mut budget = 100;
    assert!(take(&mut &PNG[..], "content/sky/a.png", &d.join("a.png"), &mut budget).unwrap());
    assert_eq!(budget, 100 - PNG.len() as u64);
    assert!(take(&mut &PNG[..], "content/sky/a.png", &d.join("a.png"), &mut budget).is_err());
    let mut budget = 8;
    assert!(matches!(
        take(&mut &PNG[..], "content/sky/b.png", &d.join("b.png"), &mut budget),
        Err(AppError::Invalid(_))
    ));
    assert_eq!(budget, 8);
    let z = d.join("link.zip");
    {
        let mut w = zip::ZipWriter::new(File::create(&z).unwrap());
        w.add_symlink("content/sky/a.png", "../../../../Windows/win.ini", zip::write::SimpleFileOptions::default())
            .unwrap();
        w.finish().unwrap();
    }
    let out = d.join("out2");
    std::fs::create_dir(&out).unwrap();
    assert_eq!(unzip(&z, &out).unwrap().skipped, 1);
    assert!(files_in(&out, MAX_FILES).unwrap().is_empty());
    std::fs::remove_dir_all(&d).unwrap();
}

#[test]
fn export_names() {
    assert_eq!(file_name("Night Sky v2"), "Night Sky v2.zip");
    assert_eq!(file_name("a/b:c*"), "a_b_c_.zip");
    assert_eq!(file_name("..."), "mod.zip");
}
