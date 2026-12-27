use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

pub fn default_data_dir() -> PathBuf {
    #[cfg(windows)]
    {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("RoALT")
    }
    #[cfg(target_os = "macos")]
    {
        home_dir()
            .map(|h| h.join("Library").join("Application Support"))
            .unwrap_or_else(std::env::temp_dir)
            .join("RoALT")
    }
    #[cfg(target_os = "linux")]
    {
        std::env::var_os("XDG_DATA_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| home_dir().map(|h| h.join(".local").join("share")))
            .unwrap_or_else(std::env::temp_dir)
            .join("roalt")
    }
}

#[cfg(unix)]
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from)
}

pub fn restrict_path(path: &Path, is_dir: bool) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let root = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| r"C:\Windows".into());
        let user = std::env::var("USERNAME").unwrap_or_default();
        let flags = if is_dir { "(OI)(CI)F" } else { "F" };
        let done = std::process::Command::new(root.join(r"System32\icacls.exe"))
            .arg(path)
            .args([
                "/inheritance:r",
                "/grant:r",
                &format!("{user}:{flags}"),
                &format!("*S-1-5-18:{flags}"),
                &format!("*S-1-5-32-544:{flags}"),
            ])
            .creation_flags(0x0800_0000)
            .output();
        match done {
            Ok(o) if o.status.success() => {}
            Ok(o) => log::warn!("could not restrict {}: icacls exit {:?}", path.display(), o.status.code()),
            Err(e) => log::warn!("could not restrict {}: {e}", path.display()),
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if is_dir { 0o700 } else { 0o600 };
        if let Err(e) = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)) {
            log::warn!("could not restrict {}: {e}", path.display());
        }
    }
}

pub fn self_exe() -> std::io::Result<PathBuf> {
    #[cfg(target_os = "linux")]
    if let Some(image) = std::env::var_os("APPIMAGE").map(PathBuf::from).filter(|p| p.is_file()) {
        return Ok(image);
    }
    std::env::current_exe()
}

pub fn open_pinned_read(path: &Path) -> std::io::Result<File> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        OpenOptions::new().read(true).share_mode(0x1).open(path)
    }
    #[cfg(not(windows))]
    {
        OpenOptions::new().read(true).open(path)
    }
}
