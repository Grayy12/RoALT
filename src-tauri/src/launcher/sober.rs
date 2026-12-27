use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::client::LinuxLaunch;
use super::client_settings;
use crate::error::{AppError, Result};
use crate::instances::process;
use crate::platform::{home_dir, host_command, restrict_path};
use crate::vault::Secret;

pub const APP_ID: &str = "org.vinegarhq.Sober";
const DOWNLOADED: [&str; 4] = ["packages", "assets", "exe", "asset_overlay"];
const SEEDED: [&str; 2] = ["config/sober/config.json", "data/sober/state"];
const LOGS: [&str; 2] = ["data/sober/appData/logs", "data/sober/sober_logs"];
const COPIES: &str = "roalt-copies.json";
const FLAGS: &str = "roalt-flags.json";
const CLOSING: Duration = Duration::from_secs(5);
const CONNECTING: Duration = Duration::from_secs(5);
const RESOLVER: &str = "/run/systemd/resolve/io.systemd.Resolve";
const WAIT_FOR_NETWORK: &str = r#"n=0; until [ "$(wc -l </proc/net/route)" -gt 1 ]; do [ $n -lt 100 ] || { echo "RoALT: no network after 10 s" >&2; exit 69; }; n=$((n+1)); sleep 0.1; done; exec "$0" "$@""#;
const OWN_NAMESPACE: [&str; 4] = ["unshare", "--user", "--map-current-user", "--net"];
const TUNNEL: &str = "/dev/net/tun";

static STARTING: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Isolation {
    None,
    Around,
    Inside,
}

fn profiles() -> Option<PathBuf> {
    Some(crate::data_dir().ok()?.0.join("sober-profiles"))
}

fn profile(root: &Path, user_id: i64) -> PathBuf {
    root.join(format!("roalt_{user_id}"))
}

fn app_dir(home: &Path) -> PathBuf {
    home.join(".var/app").join(APP_ID)
}

pub fn logs_of(home: &Path) -> Vec<PathBuf> {
    LOGS.map(|l| app_dir(home).join(l)).into()
}

pub fn flatpak_scope(app_id: &str) -> Option<&'static str> {
    ["--user", "--system"].into_iter().find(|scope| succeeds(host_command("flatpak").args(["info", scope, app_id])))
}

pub struct Prepared {
    pub command: Command,
    pub home: PathBuf,
    pub isolation: Isolation,
    pub warning: Option<String>,
    pub turn: MutexGuard<'static, ()>,
}

pub fn prepare(ctx: &LinuxLaunch<'_>, flags: Map<String, Value>, link: &Secret) -> Result<Prepared> {
    let scope = flatpak_scope(APP_ID).ok_or_else(super::client::not_installed)?;
    let real_home = home_dir().ok_or_else(|| AppError::Internal("HOME is not set.".into()))?;
    let main = app_dir(&real_home);
    if !main.join("data/sober").is_dir() {
        return Err(AppError::Invalid(tr!("Open Sober once so it can download Roblox, then launch again.")));
    }
    let home = profile(&ctx.data_dir.join("sober-profiles"), ctx.user_id);
    let turn = STARTING.lock().unwrap_or_else(|e| e.into_inner());
    if !until(CLOSING, || !homes_in_use().contains(&real_path(&home))) {
        return Err(AppError::Invalid(tr!(
            "This account's last Sober window is still open. Close it, then launch again."
        )));
    }
    let isolation = isolation(ctx.multi_instance, !homes_in_use().is_empty(), can_connect, can_go_around)?;
    let app = app_dir(&home);
    std::fs::create_dir_all(app.join("data/sober"))?;
    restrict_path(&home, true);
    refresh(&main, &app, &home.join(COPIES))
        .map_err(|why| AppError::Internal(tr!("Could not copy Roblox for this account: {why}", why = why)))?;
    let warning = apply_flags(&app.join("config/sober/config.json"), &home.join(FLAGS), flags).err();
    let settings = app.join("data/sober/appData/GlobalBasicSettings_13.xml");
    client_settings::apply_to_profile(ctx.db, ctx.user_id, settings, ctx.fps_cap.unwrap_or(0), ctx.low_graphics);

    let x11 = std::env::var_os("DISPLAY").is_some_and(|d| !d.is_empty())
        && std::env::var_os("ROALT_SOBER_DISPLAY").is_none_or(|d| d != "wayland");
    let args = command_line(isolation, scope, x11);
    let mut command = host_command(&args[0]);
    command.args(&args[1..]).arg(link.expose());
    command.env("FLATPAK_USER_DIR", flatpak_user_dir(&real_home)).env("HOME", &home);
    for name in ["XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME"] {
        command.env_remove(name);
    }
    let authority = real_home.join(".Xauthority");
    if std::env::var_os("XAUTHORITY").is_none() && authority.is_file() {
        command.env("XAUTHORITY", authority);
    }
    Ok(Prepared { command, home, isolation, warning, turn })
}

fn flatpak_user_dir(home: &Path) -> PathBuf {
    let set = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    set("FLATPAK_USER_DIR")
        .or_else(|| Some(set("XDG_DATA_HOME")?.join("flatpak")))
        .unwrap_or_else(|| home.join(".local/share/flatpak"))
}

fn isolation(
    multi: bool,
    others: bool,
    can_connect: impl FnOnce() -> Result<()>,
    can_go_around: impl FnOnce() -> bool,
) -> Result<Isolation> {
    if !others {
        return Ok(Isolation::None);
    }
    if !multi {
        return Err(AppError::Invalid(tr!(
            "Another Sober window is open. Close it, or turn on multi-instance to run several accounts."
        )));
    }
    can_connect()?;
    Ok(if can_go_around() { Isolation::Around } else { Isolation::Inside })
}

fn can_connect() -> Result<()> {
    connectable(has_pasta(), has_tunnel())
}

fn connectable(pasta: bool, tunnel: bool) -> Result<()> {
    match (pasta, tunnel) {
        (false, _) => Err(no_pasta()),
        (true, false) => Err(no_tunnel()),
        (true, true) => Ok(()),
    }
}

fn can_go_around() -> bool {
    let restricted = std::fs::read_to_string("/proc/sys/kernel/apparmor_restrict_unprivileged_userns");
    let bus = std::env::var("DBUS_SESSION_BUS_ADDRESS");
    survives_own_namespace(&restricted.unwrap_or_default(), &bus.unwrap_or_default(), can_unshare)
}

fn survives_own_namespace(apparmor_restriction: &str, session_bus: &str, can_unshare: impl FnOnce() -> bool) -> bool {
    apparmor_restriction.trim() != "1" && !session_bus.contains("abstract=") && can_unshare()
}

fn can_unshare() -> bool {
    let nested_as_flatpak_does = OWN_NAMESPACE.into_iter().chain(["--"]).chain(OWN_NAMESPACE).skip(1);
    succeeds(host_command(OWN_NAMESPACE[0]).args(nested_as_flatpak_does).args(["--", "true"]))
}

fn has_tunnel() -> bool {
    File::options()
        .read(true)
        .write(true)
        .open(TUNNEL)
        .inspect_err(|e| log::warn!("{TUNNEL} can't be opened: {e}"))
        .is_ok()
}

fn no_tunnel() -> AppError {
    AppError::Invalid(tr!(
        "A second Sober window needs its own network, and Linux can't open {device} for it. Restart the PC, which is often needed after a system update, or run {command}, then launch again.",
        device = TUNNEL,
        command = "sudo modprobe tun"
    ))
}

fn no_pasta() -> AppError {
    AppError::Invalid(tr!(
        "Sober only lets one window run at a time unless each has its own network, and this PC can't give it one. Install {package} with your package manager, then launch again.",
        package = "passt"
    ))
}

fn has_pasta() -> bool {
    succeeds(host_command("pasta").arg("--version"))
}

fn succeeds(command: &mut Command) -> bool {
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

pub fn network_abilities() -> String {
    let says = |works: bool| if works { "works" } else { "missing" };
    format!(
        "pasta {}, {TUNNEL} {}, own namespace {}, next to another window: {}",
        says(has_pasta()),
        says(has_tunnel()),
        says(can_unshare()),
        if can_go_around() { "around Sober" } else { "inside Sober" }
    )
}

pub struct Network(Child);

impl Drop for Network {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub fn connect(launcher: u32, isolation: Isolation) -> Result<Option<Network>> {
    if isolation == Isolation::None {
        until(CONNECTING, || process::start_time(launcher).is_none() || sandboxes().iter().any(|s| s.pid == launcher));
        return Ok(None);
    }
    connect_to(launcher, isolation).map(Some).map_err(|why| {
        log::warn!("Sober can't get its own network ({isolation:?}): {why}");
        AppError::Invalid(tr!("This Sober window couldn't get its own network: {why}", why = why))
    })
}

fn network_owner(launcher: u32, isolation: Isolation) -> Option<u32> {
    match isolation {
        Isolation::None => None,
        Isolation::Around => has_own_network(launcher).then_some(launcher),
        Isolation::Inside => sandboxes().into_iter().find(|s| s.pid == launcher)?.inside,
    }
}

fn has_own_network(pid: u32) -> bool {
    let network_of = |who: &str| std::fs::read_link(format!("/proc/{who}/ns/net")).ok();
    let ids_mapped = std::fs::read_to_string(format!("/proc/{pid}/gid_map")).is_ok_and(|m| !m.trim().is_empty());
    ids_mapped && network_of(&pid.to_string()).is_some_and(|its| network_of("self").is_some_and(|ours| ours != its))
}

fn connect_to(launcher: u32, isolation: Isolation) -> std::result::Result<Network, String> {
    let mut owner = None;
    until(CONNECTING, || {
        owner = network_owner(launcher, isolation);
        owner.is_some()
    });
    let inside = owner.ok_or("Flatpak didn't start its sandbox")?;
    let net = format!("/proc/{inside}/ns/net");
    let owner = File::open(&net).and_then(|n| owner_of(&n)).map_err(|e| format!("{net}: {e}"))?;
    let local_dns =
        if uses_local_dns(&std::fs::read_to_string("/etc/resolv.conf").unwrap_or_default()) { "53" } else { "none" };
    let mut errors = unnamed_file().map_err(|e| e.to_string())?;
    let pasta = host_command("pasta")
        .args([
            "--config-net",
            "--quiet",
            "--foreground",
            "-t",
            "none",
            "-u",
            "none",
            "-T",
            local_dns,
            "-U",
            local_dns,
            "--userns",
        ])
        .arg(format!("/proc/{}/fd/{}", std::process::id(), owner.as_raw_fd()))
        .args(["--netns", &net])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(errors.try_clone().map_err(|e| e.to_string())?)
        .spawn()
        .map_err(|e| format!("pasta didn't start: {e}"))?;
    let mut network = Network(pasta);
    let routes = format!("/proc/{inside}/net/route");
    let mut ended = false;
    let connected = until(CONNECTING, || {
        ended = !matches!(network.0.try_wait(), Ok(None));
        ended || std::fs::read_to_string(&routes).is_ok_and(|r| r.lines().count() > 1)
    });
    if connected && !ended {
        return Ok(network);
    }
    drop(network);
    let mut why = String::new();
    let _ = errors.rewind().and_then(|()| errors.read_to_string(&mut why));
    Err(format!("pasta: {}", why.trim()))
}

fn unnamed_file() -> std::io::Result<File> {
    let path = std::env::temp_dir().join(format!("roalt-pasta-{}", uuid::Uuid::new_v4()));
    let file = File::options().read(true).write(true).create_new(true).open(&path)?;
    std::fs::remove_file(path)?;
    Ok(file)
}

fn owner_of(net: &File) -> std::io::Result<OwnedFd> {
    const NS_GET_USERNS: libc::Ioctl = 0xb701;
    unsafe {
        match libc::ioctl(net.as_raw_fd(), NS_GET_USERNS) {
            fd if fd >= 0 => Ok(OwnedFd::from_raw_fd(fd)),
            _ => Err(std::io::Error::last_os_error()),
        }
    }
}

fn uses_local_dns(resolv_conf: &str) -> bool {
    resolv_conf
        .lines()
        .filter_map(|l| l.trim().strip_prefix("nameserver"))
        .any(|a| matches!(a.trim(), "127.0.0.1" | "::1"))
}

fn command_line(isolation: Isolation, scope: &str, x11: bool) -> Vec<String> {
    let mut line = Vec::new();
    if isolation == Isolation::Around {
        line.extend(OWN_NAMESPACE.into_iter().chain(["--", "sh", "-c", WAIT_FOR_NETWORK]).map(str::to_owned));
    }
    line.extend(["flatpak", "run", scope].map(str::to_owned));
    if x11 {
        line.extend(["--socket=x11", "--nosocket=wayland", "--env=SDL_VIDEODRIVER=x11"].map(str::to_owned));
    }
    if isolation == Isolation::Inside {
        line.extend(["--unshare=network".to_owned(), format!("--filesystem={RESOLVER}"), "--command=sh".to_owned()]);
    }
    line.push(APP_ID.to_owned());
    if isolation == Isolation::Inside {
        line.extend(["-c", WAIT_FOR_NETWORK, "sober"].map(str::to_owned));
    }
    line
}

struct Sandbox {
    pid: u32,
    inside: Option<u32>,
    data: PathBuf,
}

fn sandboxes() -> Vec<Sandbox> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()).map(PathBuf::from);
    let runtime = runtime.unwrap_or_else(|| PathBuf::from(format!("/run/user/{}", unsafe { libc::getuid() })));
    let Ok(entries) = std::fs::read_dir(runtime.join(".flatpak")) else { return Vec::new() };
    entries.flatten().filter_map(|e| sandbox(&e.path())).filter(|s| process::start_time(s.pid).is_some()).collect()
}

fn sandbox(dir: &Path) -> Option<Sandbox> {
    let info = std::fs::read_to_string(dir.join("info")).ok()?;
    let value = |key: &str| info.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('='));
    if value("name") != Some(APP_ID) {
        return None;
    }
    let bwrap: Option<Value> =
        std::fs::read(dir.join("bwrapinfo.json")).ok().and_then(|j| serde_json::from_slice(&j).ok());
    Some(Sandbox {
        pid: std::fs::read_to_string(dir.join("pid")).ok()?.trim().parse().ok()?,
        inside: bwrap.and_then(|b| u32::try_from(b.get("child-pid")?.as_u64()?).ok()),
        data: PathBuf::from(value("instance-path")?),
    })
}

fn homes_in_use() -> Vec<PathBuf> {
    sandboxes().into_iter().filter_map(|s| Some(real_path(s.data.parent()?.parent()?.parent()?))).collect()
}

fn real_path(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

fn until(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + limit;
    loop {
        if done() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Stamp {
    files: u64,
    bytes: u64,
    newest: u64,
}

fn stamp(dir: &Path) -> Option<Stamp> {
    let mut sum = Stamp { files: 0, bytes: 0, newest: 0 };
    let mut left = vec![dir.to_path_buf()];
    while let Some(dir) = left.pop() {
        for entry in std::fs::read_dir(dir).ok()?.flatten() {
            let Ok(m) = entry.metadata() else { continue };
            if m.is_dir() {
                left.push(entry.path());
                continue;
            }
            let modified =
                m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
            sum = Stamp { files: sum.files + 1, bytes: sum.bytes + m.len(), newest: sum.newest.max(modified) };
        }
    }
    Some(sum)
}

fn refresh(main: &Path, app: &Path, note: &Path) -> std::result::Result<(), String> {
    for file in SEEDED {
        let (from, to) = (main.join(file), app.join(file));
        if from.is_file() && !to.exists() {
            copy(&from, &to)?;
        }
    }
    let mut copied: BTreeMap<String, Stamp> =
        std::fs::read(note).ok().and_then(|j| serde_json::from_slice(&j).ok()).unwrap_or_default();
    for name in DOWNLOADED {
        let (from, to) = (main.join("data/sober").join(name), app.join("data/sober").join(name));
        let Some(now) = stamp(&from).filter(|s| s.files > 0) else { continue };
        if to.is_dir() && copied.get(name) == Some(&now) {
            continue;
        }
        let fresh = to.with_extension("roalt-new");
        remove(&fresh).map_err(|e| e.to_string())?;
        copy(&from, &fresh).inspect_err(|_| drop(remove(&fresh)))?;
        remove(&to).and_then(|()| std::fs::rename(&fresh, &to)).map_err(|e| e.to_string())?;
        copied.insert(name.to_owned(), now);
        let saved = serde_json::to_vec(&copied).map_err(std::io::Error::from).and_then(|j| std::fs::write(note, j));
        saved.map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn copy(from: &Path, to: &Path) -> std::result::Result<(), String> {
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let done = host_command("cp")
        .args(["-a", "--reflink=auto", "-T", "--"])
        .arg(from)
        .arg(to)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if done.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&done.stderr).trim().to_owned()) }
}

fn remove(path: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

#[derive(Serialize, Deserialize)]
struct Applied {
    ours: Value,
    was: Option<Value>,
}

fn apply_flags(config: &Path, note: &Path, set: Map<String, Value>) -> std::result::Result<(), String> {
    let skipped = |why: String| tr!("FFlags weren't applied: {why}", why = why);
    let text = match std::fs::read_to_string(config) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => "{}".to_owned(),
        Err(e) => return Err(skipped(e.to_string())),
    };
    let damaged = || skipped(tr!("Sober's config.json is damaged."));
    let mut root: Map<String, Value> = serde_json::from_str(&text).map_err(|_| damaged())?;
    let before = match root.get("fflags") {
        None => Map::new(),
        Some(Value::Object(flags)) => flags.clone(),
        Some(_) => return Err(damaged()),
    };
    let applied: BTreeMap<String, Applied> =
        std::fs::read(note).ok().and_then(|j| serde_json::from_slice(&j).ok()).unwrap_or_default();
    let mut flags = before.clone();
    for (name, a) in applied {
        if flags.get(&name) == Some(&a.ours) {
            match a.was {
                Some(was) => flags.insert(name, was),
                None => flags.remove(&name),
            };
        }
    }
    let mut now = BTreeMap::new();
    for (name, ours) in set {
        let was = flags.insert(name.clone(), ours.clone());
        now.insert(name, Applied { ours, was });
    }
    if flags == before {
        return Ok(());
    }
    root.insert("fflags".into(), flags.into());
    let save = |path: &Path, json: serde_json::Result<Vec<u8>>| -> std::result::Result<(), String> {
        let json = json.map_err(|e| skipped(e.to_string()))?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| skipped(e.to_string()))?;
        }
        crate::vault::backup::write_atomic(path, &json).map_err(|e| skipped(e.message()))
    };
    save(note, serde_json::to_vec(&now))?;
    save(config, serde_json::to_vec_pretty(&root))
}

pub fn forget_logins() {
    let Some(root) = profiles() else { return };
    let Ok(entries) = std::fs::read_dir(root) else { return };
    let in_use = homes_in_use();
    for home in entries.flatten().map(|e| e.path()).filter(|h| !in_use.contains(&real_path(h))) {
        if let Err(e) = remove(&app_dir(&home).join("data/sober/cookies")) {
            log::warn!("a closed Sober window's login couldn't be erased: {e}");
        }
    }
}

pub fn forget_account(data_dir: &Path, user_id: i64) {
    if let Err(e) = remove(&profile(&data_dir.join("sober-profiles"), user_id)) {
        log::warn!("a removed account's Sober folder couldn't be deleted: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("roalt-sober-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn flags(json: Value) -> Map<String, Value> {
        json.as_object().unwrap().clone()
    }

    #[test]
    fn the_command_names_the_installation_and_both_sockets() {
        assert_eq!(command_line(Isolation::None, "--user", false), ["flatpak", "run", "--user", APP_ID]);
        let line = command_line(Isolation::Inside, "--system", true);
        let options = ["--socket=x11", "--nosocket=wayland", "--env=SDL_VIDEODRIVER=x11", "--unshare=network"];
        assert_eq!(line[..3], ["flatpak", "run", "--system"]);
        assert_eq!(line[3..7], options);
        assert_eq!(line[8..], ["--command=sh", APP_ID, "-c", WAIT_FOR_NETWORK, "sober"]);

        let line = command_line(Isolation::Around, "--user", true);
        assert_eq!(line[..8], ["unshare", "--user", "--map-current-user", "--net", "--", "sh", "-c", WAIT_FOR_NETWORK]);
        assert_eq!(line[8..], command_line(Isolation::None, "--user", true), "Flatpak keeps its network permission");
    }

    #[test]
    fn a_home_reached_through_a_link_is_the_same_profile() {
        let dir = temp();
        let profile = dir.join("var/home/me/roalt_7");
        std::fs::create_dir_all(&profile).unwrap();
        std::os::unix::fs::symlink(dir.join("var/home"), dir.join("home")).unwrap();
        assert_eq!(real_path(&dir.join("home/me/roalt_7")), real_path(&profile));
        assert_eq!(real_path(Path::new("/no/such/folder")), Path::new("/no/such/folder"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reads_flatpaks_notes_about_a_running_sober() {
        let dir = temp();
        assert!(sandbox(&dir).is_none());
        let info = |app: &str| {
            format!("[Application]\nname={app}\n\n[Instance]\ninstance-path=/home/me/p/roalt_7/.var/app/{app}\n")
        };
        std::fs::write(dir.join("info"), info(APP_ID)).unwrap();
        std::fs::write(dir.join("pid"), "4853").unwrap();
        let s = sandbox(&dir).unwrap();
        assert_eq!((s.pid, s.inside), (4853, None));
        assert_eq!(s.data, app_dir(Path::new("/home/me/p/roalt_7")));
        std::fs::write(dir.join("bwrapinfo.json"), "{\n    \"child-pid\": 4863,\n    \"net-namespace\": 4026532279\n}")
            .unwrap();
        assert_eq!(sandbox(&dir).unwrap().inside, Some(4863));
        std::fs::write(dir.join("info"), info("org.gnome.Maps")).unwrap();
        assert!(sandbox(&dir).is_none(), "another app");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn only_a_dns_server_on_this_pc_needs_its_port() {
        assert!(uses_local_dns("# mine\nnameserver 127.0.0.1\n"));
        assert!(uses_local_dns("nameserver 192.168.1.1\nnameserver ::1"));
        assert!(!uses_local_dns("nameserver 127.0.0.53\noptions edns0"));
        assert!(!uses_local_dns(""));
    }

    #[test]
    #[ignore = "needs Flatpak, Sober, pasta and the internet"]
    fn a_sandbox_with_its_own_network_reaches_roblox() {
        let mut line = command_line(Isolation::Inside, flatpak_scope(APP_ID).unwrap(), false);
        *line.last_mut().unwrap() = "sh".into();
        assert!(!permissions_seen_in(&line, Isolation::Inside).contains("network"));
    }

    #[test]
    #[ignore = "needs Flatpak, Sober, pasta, the internet and user namespaces"]
    fn a_sandbox_inside_its_own_network_keeps_the_permission() {
        assert!(can_go_around());
        let mut line = command_line(Isolation::Around, flatpak_scope(APP_ID).unwrap(), false);
        line.insert(line.len() - 1, "--command=sh".into());
        assert!(permissions_seen_in(&line, Isolation::Around).contains("shared=network;"));
    }

    #[test]
    #[ignore = "needs Flatpak, Sober, pasta, the internet and a screen; keeps pictures"]
    fn sober_itself_opens() {
        let isolation = match std::env::var("SOBER_NETWORK").as_deref() {
            Ok("around") => Isolation::Around,
            Ok("inside") => Isolation::Inside,
            _ => Isolation::None,
        };
        let pictures = PathBuf::from(std::env::var("SOBER_PICTURES").unwrap());
        let home = temp();
        let real_home = home_dir().unwrap();
        let line = command_line(isolation, flatpak_scope(APP_ID).unwrap(), true);
        let said = pictures.join(format!("{isolation:?}.txt"));
        let mut sober = host_command(&line[0]);
        sober.args(&line[1..]).env("FLATPAK_USER_DIR", flatpak_user_dir(&real_home)).env("HOME", &home);
        let out = File::create(&said).unwrap();
        let mut sober = sober.stdout(out.try_clone().unwrap()).stderr(out).spawn().unwrap();
        let network = connect(sober.id(), isolation).unwrap();
        for (seconds, press) in [(12, true), (15, false), (30, false)] {
            std::thread::sleep(Duration::from_secs(seconds));
            let picture = pictures.join(format!("{isolation:?}-{seconds}.png"));
            assert!(succeeds(Command::new("import").args(["-window", "root"]).arg(picture)));
            if press {
                assert!(succeeds(Command::new("xdotool").args(["mousemove", "235", "500", "click", "1"])));
            }
        }
        let running = homes_in_use().contains(&real_path(&home));
        println!("{isolation:?}: running {running}\n{}", std::fs::read_to_string(&said).unwrap());
        sober.kill().and_then(|()| sober.wait()).unwrap();
        drop(network);
    }

    fn permissions_seen_in(line: &[String], isolation: Isolation) -> String {
        let home = temp();
        let real_home = home_dir().unwrap();
        let ask = r#"grep ^shared= /.flatpak-info; curl -sS -m 20 -o /dev/null -w "%{http_code}" https://www.roblox.com/; sleep 2"#;
        let mut permissions = String::new();
        for _ in 0..5 {
            let mut curl = host_command(&line[0]);
            curl.args(&line[1..]).args(["-c", ask]).env_remove("SSL_CERT_FILE").env_remove("SSL_CERT_DIR");
            curl.env("FLATPAK_USER_DIR", flatpak_user_dir(&real_home)).env("HOME", &home).stdout(Stdio::piped());
            let curl = curl.spawn().unwrap();
            let network = connect_to(curl.id(), isolation).unwrap();
            assert!(until(CONNECTING, || homes_in_use().contains(&real_path(&home))));
            let done = curl.wait_with_output().unwrap();
            let said = String::from_utf8_lossy(&done.stdout).into_owned();
            permissions = said.strip_suffix("200").unwrap_or_else(|| panic!("not connected: {said}")).to_owned();
            drop(network);
        }
        assert!(!homes_in_use().contains(&real_path(&home)));
        std::fs::remove_dir_all(&home).unwrap();
        permissions
    }

    #[test]
    fn a_second_window_needs_its_own_network() {
        let not_asked = || -> Result<()> { panic!("not asked") };
        let first = |multi| isolation(multi, false, not_asked, || panic!("not asked")).unwrap();
        assert_eq!((first(true), first(false)), (Isolation::None, Isolation::None), "the first one runs anyway");
        assert!(isolation(false, true, not_asked, || panic!("not asked")).is_err());
        assert!(isolation(true, true, || connectable(false, true), || panic!("not asked")).is_err());
        assert_eq!(isolation(true, true, || Ok(()), || true).unwrap(), Isolation::Around);
        assert_eq!(isolation(true, true, || Ok(()), || false).unwrap(), Isolation::Inside);
    }

    #[test]
    fn says_what_the_second_window_lacks() {
        let missing = |pasta, tunnel| connectable(pasta, tunnel).unwrap_err().message();
        assert!(missing(false, true).contains("passt"));
        assert!(missing(false, false).contains("passt"), "the package brings the first problem to solve");
        let tunnel = missing(true, false);
        assert!(tunnel.contains("/dev/net/tun") && tunnel.contains("sudo modprobe tun") && !tunnel.contains("passt"));
        assert!(connectable(true, true).is_ok());
    }

    #[test]
    fn wraps_sober_only_where_flatpak_still_works_in_it() {
        let bus = "unix:path=/run/user/1000/bus";
        assert!(survives_own_namespace("", bus, || true));
        assert!(survives_own_namespace("0\n", bus, || true));
        assert!(!survives_own_namespace("1\n", bus, || panic!("not asked")), "Ubuntu 24.04 and newer");
        assert!(!survives_own_namespace("", "unix:abstract=/tmp/dbus-a,guid=1", || panic!("not asked")));
        assert!(!survives_own_namespace("", bus, || false));
    }

    #[test]
    fn flags_come_and_go_without_touching_the_users_own() {
        let dir = temp();
        let (config, note) = (dir.join("sober/config.json"), dir.join(FLAGS));
        std::fs::create_dir_all(config.parent().unwrap()).unwrap();
        std::fs::write(&config, r#"{"use_opengl":true,"fflags":{"FIntMine":1,"FIntBoth":2}}"#).unwrap();
        let read = || serde_json::from_str::<Value>(&std::fs::read_to_string(&config).unwrap()).unwrap();

        apply_flags(&config, &note, flags(serde_json::json!({"FIntBoth": 9, "FIntOurs": 3}))).unwrap();
        assert_eq!(
            read(),
            serde_json::json!({"use_opengl": true, "fflags": {"FIntMine": 1, "FIntBoth": 9, "FIntOurs": 3}})
        );
        apply_flags(&config, &note, Map::new()).unwrap();
        assert_eq!(read(), serde_json::json!({"use_opengl": true, "fflags": {"FIntMine": 1, "FIntBoth": 2}}));

        std::fs::write(&config, "{ broken").unwrap();
        assert!(apply_flags(&config, &note, flags(serde_json::json!({"FIntOurs": 3}))).is_err());
        assert_eq!(std::fs::read_to_string(&config).unwrap(), "{ broken", "left alone");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_profile_gets_newer_files_and_keeps_its_own_settings() {
        let dir = temp();
        let (main, app, note) = (dir.join("main"), dir.join("app"), dir.join(COPIES));
        for (file, text) in [
            ("data/sober/packages/a/base.apk", "one"),
            ("config/sober/config.json", "{}"),
            ("data/sober/cookies", "secret"),
        ] {
            std::fs::create_dir_all(main.join(file).parent().unwrap()).unwrap();
            std::fs::write(main.join(file), text).unwrap();
        }
        let read = |file: &str| std::fs::read_to_string(app.join(file)).ok();
        refresh(&main, &app, &note).unwrap();
        assert_eq!(read("data/sober/packages/a/base.apk").as_deref(), Some("one"));
        assert_eq!(read("data/sober/cookies"), None, "the main login stays where it is");

        std::fs::write(app.join("config/sober/config.json"), "{\"mine\":1}").unwrap();
        std::fs::write(main.join("data/sober/packages/a/base.apk"), "newer").unwrap();
        refresh(&main, &app, &note).unwrap();
        assert_eq!(read("data/sober/packages/a/base.apk").as_deref(), Some("newer"));
        assert_eq!(read("config/sober/config.json").as_deref(), Some("{\"mine\":1}"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_failed_copy_leaves_nothing_behind() {
        let dir = temp();
        std::fs::write(dir.join("file"), "not a folder").unwrap();
        assert!(copy(&dir.join("missing"), &dir.join("to")).is_err());
        assert!(copy(&dir.join("file"), &dir.join("file/below")).is_err());
        assert!(!dir.join("to").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
