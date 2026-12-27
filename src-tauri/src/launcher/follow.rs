use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Child;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::sober::Network;
use crate::diagnostics::clean_tail;
use crate::instances::{logwatch, process};

const STEP: Duration = Duration::from_millis(500);
const SLACK: Duration = Duration::from_secs(2);
const CHUNK: u64 = 4 << 20;
const FOLLOWED: &str = "follow";
const ROBLOX_LINE: [&[u8]; 2] = [b"[FLog::", b"[DFLog::"];
const SOBER_PREFIX: &[u8] = b"info: Roblox: ";
const SOBER_LOG: &str = "latest.log";
const LAST_LINES: usize = 20;
const LAUNCH_LINKS: [&str; 3] = ["roblox-player", "roblox://", "roblox:1"];
const SECRETS: [&str; 3] = ["gameinfo:", "roblosecurity", "ticket"];

#[derive(Serialize, Deserialize)]
pub struct ClientLog {
    log: PathBuf,
    output: PathBuf,
    browser_tracker_id: i64,
    since_ms: u64,
    #[serde(default)]
    dirs: Vec<PathBuf>,
    #[serde(default)]
    client: (u32, u64),
    #[serde(skip)]
    source: Option<(PathBuf, u64)>,
}

impl ClientLog {
    pub fn create(browser_tracker_id: i64, dirs: Vec<PathBuf>) -> std::io::Result<(ClientLog, File)> {
        let dir = logwatch::logs_dir().ok_or_else(|| std::io::Error::other("no folder for client logs"))?;
        std::fs::create_dir_all(&dir)?;
        crate::platform::restrict_path(&dir, true);
        ClientLog::create_in(&dir, browser_tracker_id, dirs)
    }

    fn create_in(dir: &Path, browser_tracker_id: i64, dirs: Vec<PathBuf>) -> std::io::Result<(ClientLog, File)> {
        let log = ClientLog {
            log: dir.join(format!("{browser_tracker_id}_Player_last.log")),
            output: dir.join(format!("{browser_tracker_id}_output.log")),
            browser_tracker_id,
            since_ms: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64),
            dirs,
            client: (0, 0),
            source: None,
        };
        log.start()?;
        let output = File::create(&log.output)?;
        Ok((log, output))
    }

    fn start(&self) -> std::io::Result<()> {
        writeln!(File::create(&self.log)?, "[RoALT] web launch, websiteBTId is {}", self.browser_tracker_id)
    }

    pub fn follow(mut self, mut child: Child, started: u64, network: Option<Network>) {
        self.client = (child.id(), started);
        let note = self.log.with_extension(FOLLOWED);
        let saved = serde_json::to_vec(&self).map_err(std::io::Error::from).and_then(|j| std::fs::write(&note, j));
        if let Err(e) = saved {
            log::debug!("client {}: its log won't be followed after a restart: {e}", child.id());
        }
        self.spawn(move || {
            let _connected = &network;
            !matches!(child.try_wait(), Ok(None))
        });
    }

    fn spawn(mut self, mut ended: impl FnMut() -> bool + Send + 'static) {
        std::thread::spawn(move || {
            loop {
                let last = ended();
                if let Err(e) = self.step() {
                    log::debug!("client {}: its log can't be copied right now: {e}", self.client.0);
                }
                if last {
                    break;
                }
                std::thread::sleep(STEP);
            }
            if self.source.is_none() {
                log::warn!("client {} ended without a Roblox log. {}", self.client.0, self.last_words());
            }
            let _ = std::fs::remove_file(&self.output);
            let _ = std::fs::remove_file(self.log.with_extension(FOLLOWED));
            super::client::cleanup_profile_secrets();
        });
    }

    fn step(&mut self) -> std::io::Result<()> {
        if let Some(path) = self.newest()
            && self.source.as_ref().is_none_or(|(p, _)| *p != path)
        {
            self.source = Some((path, 0));
        }
        let Some((path, offset)) = &mut self.source else { return Ok(()) };
        let mut file = File::open(path)?;
        file.seek(SeekFrom::Start(*offset))?;
        let mut chunk = Vec::new();
        file.take(CHUNK).read_to_end(&mut chunk)?;
        let whole = match chunk.iter().rposition(|&b| b == b'\n') {
            Some(end) => end + 1,
            None if chunk.len() as u64 == CHUNK => chunk.len(),
            None => return Ok(()),
        };
        let kept: Vec<u8> = chunk[..whole]
            .split_inclusive(|&b| b == b'\n')
            .filter(|l| !is_secret(l))
            .flat_map(|l| l.strip_prefix(SOBER_PREFIX).unwrap_or(l))
            .copied()
            .collect();
        std::fs::OpenOptions::new().append(true).open(&self.log)?.write_all(&kept)?;
        *offset += whole as u64;
        Ok(())
    }

    fn newest(&self) -> Option<PathBuf> {
        let current = self.source.as_ref().map(|(p, _)| p);
        let newest_in = |dir: &PathBuf| {
            std::fs::read_dir(dir)
                .ok()?
                .flatten()
                .filter_map(|e| Some((self.written_since_launch(&e.path())?, e.path())))
                .filter(|(_, path)| Some(path) == current || is_roblox_log(path))
                .max()
                .map(|(_, path)| path)
        };
        let in_profile = self.dirs.iter().find_map(newest_in);
        in_profile.or_else(|| Some(self.output.clone()).filter(|p| is_roblox_log(p)))
    }

    fn written_since_launch(&self, path: &Path) -> Option<SystemTime> {
        let since = UNIX_EPOCH + Duration::from_millis(self.since_ms).saturating_sub(SLACK);
        let modified = std::fs::metadata(path).ok().filter(|m| m.is_file())?.modified().ok()?;
        (modified >= since).then_some(modified)
    }

    fn last_words(&self) -> String {
        let printed = last_lines(&self.output);
        let sober_log = self.dirs.iter().map(|d| d.join(SOBER_LOG)).find(|p| self.written_since_launch(p).is_some());
        let logged = sober_log.map(|p| last_lines(&p)).filter(|l| !l.is_empty() && *l != printed);
        let mut said = match printed.is_empty() {
            true => "It printed nothing.".to_owned(),
            false => format!("It printed:\n{}", printed.join("\n")),
        };
        if let Some(lines) = logged {
            said.push_str(&format!("\nSober's own log ends with:\n{}", lines.join("\n")));
        }
        said
    }
}

pub fn resume() {
    let Some(entries) = logwatch::logs_dir().and_then(|d| std::fs::read_dir(d).ok()) else { return };
    for note in entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == FOLLOWED)) {
        let followed = std::fs::read(&note).ok().and_then(|j| serde_json::from_slice::<ClientLog>(&j).ok());
        let Some(mut log) = followed.filter(|l| process::start_time(l.client.0) == Some(l.client.1)) else {
            let _ = std::fs::remove_file(&note);
            continue;
        };
        let (pid, started) = log.client;
        if let Err(e) = log.start().and_then(|()| log.step()) {
            log::warn!("client {pid}: its log can't be followed again: {e}");
            continue;
        }
        log.spawn(move || process::start_time(pid) != Some(started));
    }
}

fn is_roblox_log(path: &Path) -> bool {
    let mut head = Vec::new();
    File::open(path).and_then(|f| f.take(CHUNK).read_to_end(&mut head)).is_ok()
        && ROBLOX_LINE.iter().any(|mark| head.windows(mark.len()).any(|w| w == *mark))
}

fn last_lines(path: &Path) -> Vec<String> {
    let has_link = |line: &str| LAUNCH_LINKS.iter().any(|l| line.to_ascii_lowercase().contains(l));
    clean_tail(path, LAST_LINES, &[]).into_iter().filter(|l| !has_link(l) && !is_secret(l.as_bytes())).collect()
}

fn is_secret(line: &[u8]) -> bool {
    let line = String::from_utf8_lossy(line).to_ascii_lowercase();
    SECRETS.iter().any(|s| line.contains(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_whole_lines_from_the_profile_and_leaves_secrets_out() {
        let dir = std::env::temp_dir().join(format!("roalt-follow-{}", uuid::Uuid::new_v4()));
        let profile = dir.join("profile");
        std::fs::create_dir_all(&profile).unwrap();
        let (mut log, mut output) = ClientLog::create_in(&dir, 42, vec![profile.clone()]).unwrap();
        let text = |l: &ClientLog| std::fs::read_to_string(&l.log).unwrap();
        let header = "[RoALT] web launch, websiteBTId is 42\n";

        writeln!(output, "starting").unwrap();
        log.step().unwrap();
        assert_eq!(text(&log), header, "nothing from Roblox yet");

        let file = profile.join("0.700.0_last.log");
        std::fs::write(&file, "1,[FLog::Output] one\nx,roblox-player:1+gameinfo:abc\n2,[FLog::Out").unwrap();
        log.step().unwrap();
        assert_eq!(text(&log), format!("{header}1,[FLog::Output] one\n"));
        std::fs::OpenOptions::new().append(true).open(&file).unwrap().write_all(b"put] two\n").unwrap();
        log.step().unwrap();
        assert_eq!(text(&log), format!("{header}1,[FLog::Output] one\n2,[FLog::Output] two\n"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reads_sobers_lines_as_robloxs_own() {
        let dir = std::env::temp_dir().join(format!("roalt-follow-{}", uuid::Uuid::new_v4()));
        let (own, sober) = (dir.join("own"), dir.join("sober"));
        std::fs::create_dir_all(&own).unwrap();
        std::fs::create_dir_all(&sober).unwrap();
        let (mut log, mut output) = ClientLog::create_in(&dir, 7, vec![own.clone(), sober.clone()]).unwrap();
        let join =
            "2026-12-25T21:26:33.238Z,2.238265,75d884c0,6 [FLog::Output] ! Joining game 'a' place 5 at 1.2.3.4\n";
        write!(output, "info: app: lifecycle: app_main\ninfo: Roblox: {join}").unwrap();
        log.step().unwrap();
        assert!(std::fs::read_to_string(&log.log).unwrap().ends_with(join));

        std::fs::write(own.join("0.1_last.log"), join).unwrap();
        log.step().unwrap();
        std::fs::write(sober.join(SOBER_LOG), format!("info: Roblox: {join}")).unwrap();
        assert_eq!(log.newest(), Some(own.join("0.1_last.log")), "Sober's copy never takes over");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn keeps_what_a_client_said_before_it_ended_early() {
        let dir = std::env::temp_dir().join(format!("roalt-follow-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (log, mut output) = ClientLog::create_in(&dir, 7, vec![dir.join("missing"), dir.clone()]).unwrap();
        assert_eq!(log.last_words(), "It printed nothing.");
        for n in 0..30 {
            writeln!(output, "info: app: line {n}").unwrap();
        }
        writeln!(output, "opening roblox-player:1+launchmode:play").unwrap();
        writeln!(output, "opening ROBLOX://experiences/start?placeId=5").unwrap();
        writeln!(output, "Cookie: .ROBLOSECURITY=abc").unwrap();
        writeln!(output, "error: no network permission").unwrap();
        let said = log.last_words();
        assert!(said.contains("line 29") && !said.contains("line 13\n") && said.ends_with("no network permission"));
        assert!(!said.to_ascii_lowercase().contains("roblo"), "{said}");

        std::fs::write(dir.join(SOBER_LOG), "info: app: crashed\nticket abc\n").unwrap();
        assert!(log.last_words().ends_with("Sober's own log ends with:\ninfo: app: crashed"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn falls_back_to_what_the_client_prints() {
        let dir = std::env::temp_dir().join(format!("roalt-follow-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (mut log, mut output) = ClientLog::create_in(&dir, 7, vec![dir.join("missing")]).unwrap();
        writeln!(output, "[FLog::Output] printed").unwrap();
        log.step().unwrap();
        assert!(std::fs::read_to_string(&log.log).unwrap().ends_with("[FLog::Output] printed\n"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
