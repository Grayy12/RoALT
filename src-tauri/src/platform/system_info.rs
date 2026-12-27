pub fn system_language() -> String {
    #[cfg(windows)]
    {
        use windows::Win32::Globalization::{GetUserDefaultUILanguage, LCIDToLocaleName};
        let mut buf = [0u16; 85];
        let n = unsafe { LCIDToLocaleName(GetUserDefaultUILanguage() as u32, Some(&mut buf), 0) };
        if n == 0 {
            log::debug!("LCIDToLocaleName failed: {}", windows::core::Error::from_thread());
        }
        String::from_utf16_lossy(&buf[..(n.max(1) as usize - 1)])
    }
    #[cfg(target_os = "macos")]
    {
        use objc2_foundation::NSLocale;
        let langs = NSLocale::preferredLanguages();
        langs.firstObject().map(|s| s.to_string()).unwrap_or_default()
    }
    #[cfg(target_os = "linux")]
    {
        for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
            if let Ok(val) = std::env::var(key) {
                let trimmed = val.trim();
                if !trimmed.is_empty()
                    && !trimmed.eq_ignore_ascii_case("C")
                    && !trimmed.eq_ignore_ascii_case("POSIX")
                    && !trimmed.starts_with("C.")
                {
                    return trimmed.split(['.', '@']).next().unwrap_or("").to_owned();
                }
            }
        }
        String::new()
    }
}

pub fn local_now() -> (u16, u16, u16, u16, u16, u16) {
    #[cfg(windows)]
    {
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        (t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
    }
    #[cfg(unix)]
    {
        unsafe {
            let now = libc::time(std::ptr::null_mut());
            let mut tm: libc::tm = std::mem::zeroed();
            if libc::localtime_r(&now, &mut tm).is_null() {
                return (1970, 1, 1, 0, 0, 0);
            }
            (
                (tm.tm_year + 1900).max(0) as u16,
                (tm.tm_mon + 1).clamp(1, 12) as u16,
                tm.tm_mday.clamp(1, 31) as u16,
                tm.tm_hour.clamp(0, 23) as u16,
                tm.tm_min.clamp(0, 59) as u16,
                tm.tm_sec.clamp(0, 59) as u16,
            )
        }
    }
}

pub fn os_version_line() -> String {
    #[cfg(windows)]
    {
        use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
        let reg = |value| {
            crate::launcher::client::reg_string(
                HKEY_LOCAL_MACHINE,
                r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
                Some(value),
            )
            .unwrap_or_default()
        };
        format!("{} {} (build {})", reg("ProductName"), reg("DisplayVersion"), reg("CurrentBuildNumber"))
    }
    #[cfg(target_os = "macos")]
    {
        use objc2_foundation::NSProcessInfo;
        let info = NSProcessInfo::processInfo();
        format!("macOS {} ({})", info.operatingSystemVersionString(), std::env::consts::ARCH)
    }
    #[cfg(target_os = "linux")]
    {
        let pretty = ["/etc/os-release", "/usr/lib/os-release"].into_iter().find_map(|p| {
            std::fs::read_to_string(p).ok()?.lines().find_map(|l| {
                let v = l.strip_prefix("PRETTY_NAME=")?;
                Some(v.trim().trim_matches('"').to_owned())
            })
        });
        format!("{} ({})", pretty.unwrap_or_else(|| "Linux".into()), std::env::consts::ARCH)
    }
}

#[cfg(target_os = "linux")]
pub fn linux_setup() -> String {
    let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "unknown".into());
    format!(
        "Desktop: {}, session: {}, AppImage: {}, WebKitGTK: {}\nSober's network: {}\n",
        var("XDG_CURRENT_DESKTOP"),
        var("XDG_SESSION_TYPE"),
        std::env::var_os("APPIMAGE").is_some(),
        tauri::webview_version().unwrap_or_else(|e| e.to_string()),
        crate::launcher::sober::network_abilities()
    )
}

pub fn cpu_brand() -> String {
    #[cfg(windows)]
    {
        use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
        crate::launcher::client::reg_string(
            HKEY_LOCAL_MACHINE,
            r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
            Some("ProcessorNameString"),
        )
        .unwrap_or_default()
    }
    #[cfg(target_os = "macos")]
    {
        sysctl_string(c"machdep.cpu.brand_string")
            .unwrap_or_else(|| format!("Apple Silicon ({})", std::env::consts::ARCH))
    }
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string("/proc/cpuinfo")
            .ok()
            .and_then(|s| {
                s.lines().find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    let k = k.trim();
                    (k == "model name" || k == "Model" || k == "Hardware")
                        .then(|| v.trim().to_owned())
                        .filter(|v| !v.is_empty())
                })
            })
            .unwrap_or_else(|| format!("Linux CPU ({})", std::env::consts::ARCH))
    }
}

#[cfg(target_os = "macos")]
pub fn sysctl_string(name: &std::ffi::CStr) -> Option<String> {
    let mut size: libc::size_t = 0;
    if unsafe { libc::sysctlbyname(name.as_ptr(), std::ptr::null_mut(), &mut size, std::ptr::null_mut(), 0) } != 0
        || size == 0
    {
        return None;
    }
    let mut buf = vec![0u8; size];
    if unsafe { libc::sysctlbyname(name.as_ptr(), buf.as_mut_ptr().cast(), &mut size, std::ptr::null_mut(), 0) } != 0 {
        return None;
    }
    buf.truncate(size);
    while buf.last() == Some(&0) {
        buf.pop();
    }
    String::from_utf8(buf).ok().filter(|s| !s.is_empty())
}
