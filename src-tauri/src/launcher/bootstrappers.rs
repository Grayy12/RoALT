use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError, RwLock};
use std::time::{Duration, Instant};

use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

use super::client::{self, is_roalt, is_roblox, players_in, reg_string, reg_subkeys, same_path};
use crate::model::Bootstrapper;
use crate::mods::inside;

const TAKE_A_BARE_LINK: [&str; 5] = ["Bloxstrap", "Corestrap", "Fishstrap", "Froststrap", "Voidstrap"];
const BUILD_FOLDERS: [&str; 2] = ["Versions", "RblxVersions"];
const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
const UNINSTALL_32: &str = r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall";
const FRESH: Duration = Duration::from_secs(60);

#[derive(Clone, Default)]
struct Found {
    programs: Vec<Bootstrapper>,
    builds: Vec<PathBuf>,
    launchable_builds: Vec<PathBuf>,
}

struct Installed {
    name: String,
    exe: PathBuf,
}

static FOUND: Mutex<Option<(Instant, Found)>> = Mutex::new(None);
static CHOSEN: RwLock<String> = RwLock::new(String::new());

fn cache() -> MutexGuard<'static, Option<(Instant, Found)>> {
    FOUND.lock().unwrap_or_else(PoisonError::into_inner)
}

fn found() -> Found {
    let mut cache = cache();
    if let Some((_, found)) = cache.as_ref().filter(|(at, _)| at.elapsed() < FRESH) {
        return found.clone();
    }
    let roots: Vec<PathBuf> =
        ["LOCALAPPDATA", "APPDATA"].iter().filter_map(std::env::var_os).map(PathBuf::from).collect();
    let handlers: Vec<PathBuf> = client::handlers().filter(|p| p.is_file()).collect();
    let found = detect(&handlers, installed(), &roots);
    *cache = Some((Instant::now(), found.clone()));
    found
}

pub fn rescan() {
    *cache() = None;
}

pub fn list() -> Vec<Bootstrapper> {
    found().programs
}

pub fn build_dirs() -> Vec<PathBuf> {
    found().builds
}

pub fn launchable_build_dirs() -> Vec<PathBuf> {
    found().launchable_builds
}

pub fn choose(path: &str) {
    path.clone_into(&mut CHOSEN.write().unwrap_or_else(PoisonError::into_inner));
}

pub fn chosen() -> Option<PathBuf> {
    let path = CHOSEN.read().unwrap_or_else(PoisonError::into_inner).clone();
    if path.is_empty() {
        return None;
    }
    let exe = usable(&list(), Path::new(&path)).filter(|p| p.is_file());
    if exe.is_none() {
        log::debug!("the chosen bootstrapper {path} isn't there or can't be launched: Roblox starts as on Automatic");
    }
    exe
}

pub fn can_choose(path: &str) -> bool {
    usable(&list(), Path::new(path)).is_some()
}

fn usable(programs: &[Bootstrapper], path: &Path) -> Option<PathBuf> {
    programs.iter().find(|p| p.launchable && same_path(Path::new(&p.path), path)).map(|p| PathBuf::from(&p.path))
}

pub fn manager_of(exe: &Path) -> Option<String> {
    let programs = list();
    let beside = |p: &&Bootstrapper| Path::new(&p.path).parent().is_some_and(|dir| inside(exe, dir));
    programs.iter().find(beside).or_else(|| programs.iter().find(|p| p.handler)).map(|p| p.name.clone())
}

pub fn is_known(name: &std::ffi::OsStr) -> bool {
    TAKE_A_BARE_LINK.iter().any(|k| name.eq_ignore_ascii_case(k))
}

fn known_name(exe: &Path) -> Option<&'static str> {
    let stem = exe.file_stem()?;
    TAKE_A_BARE_LINK.into_iter().find(|k| stem.eq_ignore_ascii_case(k))
}

fn is_exe(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe"))
}

fn icon_path(icon: &str) -> PathBuf {
    let icon = icon.trim();
    let file =
        icon.rsplit_once(',').filter(|(_, index)| index.trim().parse::<i32>().is_ok()).map_or(icon, |(file, _)| file);
    client::unquote(file.to_owned())
}

fn installed() -> Vec<Installed> {
    [(HKEY_CURRENT_USER, UNINSTALL), (HKEY_LOCAL_MACHINE, UNINSTALL), (HKEY_LOCAL_MACHINE, UNINSTALL_32)]
        .into_iter()
        .flat_map(|(root, key)| reg_subkeys(root, key).into_iter().map(move |sub| (root, format!(r"{key}\{sub}"))))
        .filter_map(|(root, key)| {
            Some(Installed {
                exe: icon_path(&reg_string(root, &key, Some("DisplayIcon"))?),
                name: reg_string(root, &key, Some("DisplayName")).unwrap_or_default(),
            })
        })
        .filter(|i| is_exe(&i.exe) && i.exe.is_file())
        .collect()
}

fn builds_in(base: &Path) -> Vec<PathBuf> {
    BUILD_FOLDERS.iter().map(|f| base.join(f)).filter(|d| !players_in(d).is_empty()).collect()
}

fn add_folders(to: &mut Vec<PathBuf>, folders: &[PathBuf]) {
    for folder in folders {
        if !to.iter().any(|f| same_path(f, folder)) {
            to.push(folder.clone());
        }
    }
}

fn program_in(base: &Path) -> Option<PathBuf> {
    let exes: Vec<PathBuf> = std::fs::read_dir(base)
        .ok()?
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| is_exe(p) && !is_roblox(p))
        .collect();
    let named_like_its_folder =
        |p: &&PathBuf| p.file_stem().zip(base.file_name()).is_some_and(|(exe, dir)| exe.eq_ignore_ascii_case(dir));
    exes.iter()
        .find(|p| known_name(p).is_some())
        .or_else(|| exes.iter().find(named_like_its_folder))
        .or_else(|| exes.first().filter(|_| exes.len() == 1))
        .cloned()
}

fn detect(handlers: &[PathBuf], installed: Vec<Installed>, roots: &[PathBuf]) -> Found {
    let foreign = |exe: &Path| !is_roblox(exe) && !is_roalt(exe) && !client::in_store(exe);
    let bases = roots
        .iter()
        .filter_map(|r| std::fs::read_dir(r).ok())
        .flatten()
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|d| d.file_name().is_some_and(|n| !n.eq_ignore_ascii_case("Roblox")));
    let (mut builds, mut launchable_builds, mut guessed) = (Vec::new(), Vec::new(), Vec::new());
    for base in bases {
        let own = builds_in(&base);
        if !own.is_empty() {
            guessed.extend(program_in(&base).map(|exe| (exe, String::new())));
            add_folders(&mut builds, &own);
            if base.file_name().is_some_and(is_known) {
                add_folders(&mut launchable_builds, &own);
            }
        }
    }

    let (known, other): (Vec<_>, Vec<_>) =
        installed.into_iter().map(|i| (i.exe, i.name)).partition(|(exe, _)| known_name(exe).is_some());
    let opens_links = handlers.iter().map(|h| (h.clone(), String::new()));
    let with_builds = other.into_iter().filter(|(exe, _)| exe.parent().is_some_and(|dir| !builds_in(dir).is_empty()));
    let mut programs: Vec<Bootstrapper> = Vec::new();
    for (exe, title) in known.into_iter().chain(opens_links).chain(with_builds).chain(guessed) {
        let Some(dir) = exe.parent().filter(|_| foreign(&exe)) else { continue };
        if programs.iter().any(|p| Path::new(&p.path).parent().is_some_and(|d| same_path(d, dir))) {
            continue;
        }
        let own = builds_in(dir);
        add_folders(&mut builds, &own);
        let brand = known_name(&exe);
        let handler = handlers
            .iter()
            .any(|h| same_path(h, &exe) || (brand.is_some() && h.parent().is_some_and(|d| same_path(d, dir))));
        let stem = || exe.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let name = brand.map(str::to_owned).unwrap_or_else(|| if title.is_empty() { stem() } else { title });
        let launchable = handler || brand.is_some();
        if launchable {
            add_folders(&mut launchable_builds, &own);
        }
        programs.push(Bootstrapper { name, path: exe.display().to_string(), handler, launchable });
    }
    Found { programs, builds, launchable_builds }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Pc(PathBuf);

    impl Pc {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!("roalt-straps-{}", uuid::Uuid::new_v4())))
        }

        fn file(&self, path: &str) -> PathBuf {
            let file = self.0.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(&file, b"").unwrap();
            file
        }

        fn detect(&self, handlers: &[PathBuf], installed: &[(&str, &PathBuf)]) -> Found {
            let installed =
                installed.iter().map(|(name, exe)| Installed { name: (*name).into(), exe: (*exe).clone() }).collect();
            detect(handlers, installed, &[self.0.join("Local"), self.0.join("Roaming")])
        }
    }

    impl Drop for Pc {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn names(found: &Found) -> Vec<&str> {
        let mut names: Vec<&str> = found.programs.iter().map(|p| p.name.as_str()).collect();
        names.sort_unstable();
        names
    }

    #[test]
    fn a_folder_counts_only_with_roblox_inside() {
        let pc = Pc::new();
        pc.file(r"Local\Mantra\Versions\1.2\Mantra.exe");
        pc.file(r"Local\Mantra\Mantra.exe");
        pc.file(r"Local\Roblox\Versions\version-a\RobloxPlayerBeta.exe");
        pc.file(r"Local\Fishstrap\Versions\version-a\RobloxPlayerBeta.exe");
        pc.file(r"Local\Fishstrap\Fishstrap.exe");
        pc.file(r"Roaming\Froststrap\Versions\version-a\RobloxPlayerBeta.exe");
        pc.file(r"Local\Voidstrap\RblxVersions\version-a\RobloxPlayerBeta.exe");
        pc.file(r"Local\Voidstrap\Voidstrap.exe");
        pc.file(r"Local\Newstrap\Versions\version-a\RobloxPlayerBeta.exe");
        pc.file(r"Local\Newstrap\Newstrap.exe");
        pc.file(r"Local\Newstrap\Updater.exe");
        let found = pc.detect(&[], &[]);
        assert_eq!(names(&found), ["Fishstrap", "Newstrap", "Voidstrap"], "Froststrap's program is elsewhere");
        assert_eq!(found.builds.len(), 4);
        assert_eq!(found.launchable_builds.len(), 3);
        assert!(
            !found.launchable_builds.contains(&pc.0.join(r"Local\Newstrap\Versions")),
            "no sign-in goes to a program nobody picked"
        );
        assert!(found.programs.iter().all(|p| !p.handler && p.launchable == (p.name != "Newstrap")));
    }

    #[test]
    fn a_renamed_bootstrapper_is_listed_once_as_what_its_uninstaller_names() {
        let pc = Pc::new();
        pc.file(r"Local\Bloxstrap\Versions\version-a\RobloxPlayerBeta.exe");
        let old = pc.file(r"Local\Bloxstrap\Bloxstrap.exe");
        let new = pc.file(r"Local\Bloxstrap\Corestrap.exe");
        let found = pc.detect(std::slice::from_ref(&old), &[("Bloxstrap", &new)]);
        assert_eq!(found.launchable_builds, [pc.0.join(r"Local\Bloxstrap\Versions")]);
        assert_eq!(
            found.programs,
            [Bootstrapper {
                name: "Corestrap".into(),
                path: new.display().to_string(),
                handler: true,
                launchable: true
            }]
        );
        assert_eq!(usable(&found.programs, &old), None);
    }

    #[test]
    fn custom_folders_are_found_through_the_uninstaller_or_the_link_handler() {
        let pc = Pc::new();
        let froststrap = pc.file(r"Games\Frost\Froststrap.exe");
        let mine = pc.file(r"Games\Mine\Mine.exe");
        let titled = pc.file(r"Games\Titled\app.exe");
        pc.file(r"Games\Titled\Versions\version-a\RobloxPlayerBeta.exe");
        let other = pc.file(r"Games\Other\Other.exe");
        let player = pc.file(r"Games\Roblox\RobloxPlayerBeta.exe");
        let roalt = pc.file(r"Games\RoALT\RoALT.exe");
        let found = pc.detect(
            &[mine.clone(), roalt],
            &[("Froststrap", &froststrap), ("Titled strap", &titled), ("Other", &other), ("Roblox Player", &player)],
        );
        assert_eq!(names(&found), ["Froststrap", "Mine", "Titled strap"]);
        assert_eq!((found.builds, found.launchable_builds), (vec![pc.0.join(r"Games\Titled\Versions")], vec![]));
        assert_eq!(usable(&found.programs, &mine), Some(mine), "it opens Roblox links");
        assert_eq!(usable(&found.programs, &froststrap), Some(froststrap));
        assert_eq!(usable(&found.programs, &titled), None);
        assert_eq!(usable(&found.programs, Path::new(r"C:\Windows\System32\cmd.exe")), None);
    }

    #[test]
    fn reads_the_program_from_an_icon() {
        let exe = Path::new(r"C:\B\Bloxstrap.exe");
        for icon in
            [r"C:\B\Bloxstrap.exe", r"C:\B\Bloxstrap.exe,0", r#""C:\B\Bloxstrap.exe",-1"#, r#" "C:\B\Bloxstrap.exe" "#]
        {
            assert_eq!(icon_path(icon), exe, "{icon}");
        }
        assert_eq!(icon_path(r"C:\A, B\x.exe"), Path::new(r"C:\A, B\x.exe"));
    }
}
