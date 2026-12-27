use super::*;

const XML: &str = "<roblox>\n\t<Item class=\"UserGameSettings\">\n\t\t<Properties>\n\t\t\t<int name=\"FramerateCap\">240</int>\n\t\t\t<int name=\"GraphicsQualityLevel\">19</int>\n\t\t\t<token name=\"SavedQualityLevel\">9</token>\n\t\t</Properties>\n\t</Item>\n</roblox>";
const MINE: Values = [Some(240), Some(19), Some(9)];
const LOW: Values = [Some(15), Some(1), Some(1)];

struct TestFile(PathBuf);

impl TestFile {
    fn new(name: &str, text: Option<&str>) -> Self {
        let f = TestFile(std::env::temp_dir().join(format!("roalt-test-{name}-{}.xml", std::process::id())));
        let _ = std::fs::remove_file(&f.0);
        if let Some(t) = text {
            std::fs::write(&f.0, t).unwrap();
        }
        f
    }
    fn text(&self) -> String {
        std::fs::read_to_string(&self.0).unwrap()
    }
    fn put(&self, text: &str) {
        std::fs::write(&self.0, text).unwrap();
    }
}

impl Drop for TestFile {
    fn drop(&mut self) {
        let _ = set_readonly(&self.0, false);
        let _ = std::fs::remove_file(&self.0);
    }
}

#[test]
fn reads_and_writes_only_its_settings() {
    assert_eq!(read(XML), MINE);
    let t = write(XML, LOW);
    assert_eq!(read(&t), LOW);
    assert_eq!(write(&t, MINE), XML, "putting back restores the file exactly");
    assert_eq!(read(&set(XML, KEYS[0], None)), [None, Some(19), Some(9)]);
}

#[test]
fn adds_a_missing_setting_in_the_files_layout() {
    let bare = XML.replace("\t\t\t<int name=\"FramerateCap\">240</int>\n", "");
    let t = set(&bare, KEYS[0], Some(30));
    assert!(t.contains("\t\t\t<int name=\"FramerateCap\">30</int>\n\t\t</Properties>"), "{t}");
    assert_eq!(set(&t, KEYS[0], None).replace("\t\t\t\n", ""), bare);
    assert_eq!(set("<roblox/>", KEYS[0], Some(30)), "<roblox/>", "no Properties: left alone");
    assert_eq!(read("not xml"), [None; 3]);
    assert_eq!(read(&write(EMPTY, LOW)), LOW, "a missing file starts empty");
}

#[test]
fn a_launch_changes_only_what_it_asks_for() {
    assert_eq!(for_launch(MINE, 0, false), MINE);
    assert_eq!(for_launch(MINE, 30, false), [Some(30), Some(19), Some(9)]);
    assert_eq!(for_launch(MINE, 0, true), [Some(240), Some(1), Some(1)]);
}

#[test]
fn settles_each_setting_on_its_own() {
    let kept = || Kept { user: Some(MINE), ours: [vec![15], vec![1], vec![1]] };
    let mut k = kept();
    assert_eq!(settle_values(&mut k, [Some(15), Some(3), Some(1)]), [Some(240), Some(3), Some(9)]);
    assert_eq!(k.user, Some([Some(240), Some(3), Some(9)]));
    let mut k = kept();
    assert_eq!(settle_values(&mut k, [Some(144), Some(19), Some(9)]), [Some(144), Some(19), Some(9)]);
    assert_eq!(k.user, Some([Some(144), Some(19), Some(9)]));
    let mut k = Kept::default();
    assert_eq!(settle_values(&mut k, LOW), LOW);
    assert_eq!(k.user, Some(LOW));
    let back: Kept = serde_json::from_str(&serde_json::to_string(&kept()).unwrap()).unwrap();
    assert_eq!(back, kept());
}

#[test]
fn launches_and_closing_clients_leave_the_users_settings() {
    let db = Db::open_in_memory().unwrap();
    let f = TestFile::new("cycle", Some(XML));

    let undo = apply_at(&db, f.0.clone(), 15, true).expect("the launch's values are written");
    assert_eq!(read(&f.text()), LOW);
    undo.put_back();
    assert_eq!(f.text(), XML, "the user's own are back");

    f.put(&write(XML, LOW));
    assert!(settle(&db, &f.0));
    assert_eq!(f.text(), XML);
    f.put(&write(XML, LOW));
    apply_at(&db, f.0.clone(), 30, false).unwrap().put_back();
    assert_eq!(f.text(), XML);

    let mine = [Some(144), Some(19), Some(9)];
    f.put(&write(XML, mine));
    assert!(settle(&db, &f.0));
    assert_eq!(read(&f.text()), mine);
    assert_eq!(load(&db).user, Some(mine));
    let undo = apply_at(&db, f.0.clone(), 15, true).unwrap();
    f.put(&write(XML, [Some(60), Some(1), Some(1)]));
    undo.put_back();
    assert_eq!(read(&f.text()), [Some(60), Some(19), Some(9)]);

    let now = f.text();
    let undo = apply_at(&db, f.0.clone(), 0, false).expect("held until its client has read the file");
    assert_eq!(f.text(), now);
    undo.put_back();
    assert_eq!(f.text(), now);
    f.put(&write(XML, LOW));
    let undo = apply_at(&db, f.0.clone(), 0, false).unwrap();
    assert_eq!(read(&f.text()), [Some(60), Some(19), Some(9)]);
    undo.put_back();

    f.put(&write(XML, LOW));
    restore_at(&db, &f.0);
    assert_eq!(read(&f.text()), [Some(60), Some(19), Some(9)]);
}

#[test]
fn a_client_closing_during_a_launch_doesnt_change_what_the_new_one_reads() {
    let db = Db::open_in_memory().unwrap();
    let f = TestFile::new("closing", Some(XML));
    apply_at(&db, f.0.clone(), 15, true).unwrap().put_back();
    let mut undo = apply_at(&db, f.0.clone(), 30, true).unwrap();
    let want = [Some(30), Some(1), Some(1)];
    assert_eq!(read(&f.text()), want);
    undo.keep();
    assert_eq!(read(&f.text()), want, "nothing to do");

    f.put(&write(XML, LOW));
    undo.keep();
    assert_eq!(read(&f.text()), want);
    undo.put_back();
    assert_eq!(f.text(), XML);

    let mut undo = apply_at(&db, f.0.clone(), 30, false).unwrap();
    f.put(&write(XML, [Some(144), Some(19), Some(5)]));
    undo.keep();
    assert_eq!(read(&f.text()), [Some(30), Some(19), Some(5)]);
    undo.put_back();
    assert_eq!(read(&f.text()), [Some(144), Some(19), Some(5)]);

    let mut undo = apply_at(&db, f.0.clone(), 30, false).unwrap();
    f.put("<roblox>");
    undo.keep();
    assert_eq!(f.text(), "<roblox>");
    f.put(&write(XML, [Some(144), Some(19), Some(5)]));
    undo.keep();
    assert_eq!(read(&f.text()), [Some(30), Some(19), Some(5)]);

    let stop = std::sync::atomic::AtomicBool::new(true);
    undo.keep_until(&stop).put_back();
    assert_eq!(read(&f.text()), [Some(144), Some(19), Some(5)]);
}

#[test]
fn leaves_a_file_being_written_alone() {
    let db = Db::open_in_memory().unwrap();
    let f = TestFile::new("partial", Some(XML));
    assert!(settle(&db, &f.0));
    f.put("");
    assert!(!settle(&db, &f.0), "empty: look again");
    f.put(&write(XML, LOW)[..60]);
    assert!(!settle(&db, &f.0), "half written: look again");
    assert_eq!(load(&db).user, Some(MINE), "the user's own are untouched");
    assert!(apply_at(&db, f.0.clone(), 15, true).is_none(), "a launch doesn't write over it");
    assert_eq!(f.text(), write(XML, LOW)[..60]);
}

#[test]
fn writes_a_read_only_file_and_keeps_it_read_only() {
    let db = Db::open_in_memory().unwrap();
    let f = TestFile::new("readonly", Some(XML));
    set_readonly(&f.0, true).unwrap();
    let undo = apply_at(&db, f.0.clone(), 15, true).expect("written despite read-only");
    assert_eq!(read(&f.text()), LOW);
    assert!(std::fs::metadata(&f.0).unwrap().permissions().readonly());
    undo.put_back();
    assert_eq!(f.text(), XML);
    assert!(std::fs::metadata(&f.0).unwrap().permissions().readonly());
    assert!(!f.0.with_extension("xml.roalt").exists(), "no temporary file left");
}

#[test]
fn starts_a_missing_file() {
    let db = Db::open_in_memory().unwrap();
    let f = TestFile::new("missing", None);
    let undo = apply_at(&db, f.0.clone(), 15, true).expect("written to a new file");
    assert_eq!(read(&f.text()), LOW);
    undo.put_back();
    assert_eq!(read(&f.text()), [None; 3], "the user had none of them");
    assert!(f.text().trim_end().ends_with("</roblox>"));
    let roblox = f.text();
    assert_eq!(replace(&f.0, EMPTY, None).unwrap_err().kind(), ErrorKind::Interrupted);
    assert_eq!(f.text(), roblox);

    let none = TestFile::new("missing-alone", None);
    apply_at(&db, none.0.clone(), 0, false).expect("held until read").put_back();
    assert!(!none.0.exists(), "leaving Roblox alone creates nothing");
}

#[test]
fn knows_when_the_client_has_read_the_file() {
    assert!(!shows_read(b"[FLog::FlagFetchingStarterModule] Successfully loaded flags"));
    assert!(!shows_read(b"x ! Joining game 'abc' place 1818 at 1.2.3.4"), "a join comes before the read");
    assert!(shows_read(b"x [FLog::Graphics] SceneManager: resizing main targets to 1004x758"));
    assert!(shows_read(b"x [FLog::Network] Replicator created: 000000007A26CF00"), "in a game");
}
