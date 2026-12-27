#[cfg(windows)]
use std::path::PathBuf;

#[cfg(target_os = "linux")]
use super::host_command;

#[cfg(windows)]
const NO_SHUTDOWN_IN_PROGRESS: i32 = 1116;

pub fn on_ac_power() -> Option<bool> {
    #[cfg(windows)]
    {
        use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
        let mut p = SYSTEM_POWER_STATUS::default();
        unsafe { GetSystemPowerStatus(&mut p) }.ok()?;
        match p.ACLineStatus {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }
    #[cfg(target_os = "macos")]
    {
        use objc2_core_foundation::CFString;
        use std::ffi::c_void;
        #[link(name = "CoreFoundation", kind = "framework")]
        unsafe extern "C" {
            fn CFRelease(cf: *const c_void);
        }
        #[link(name = "IOKit", kind = "framework")]
        unsafe extern "C" {
            fn IOPSCopyPowerSourcesInfo() -> *const c_void;
            fn IOPSGetProvidingPowerSourceType(snapshot: *const c_void) -> *const CFString;
        }
        unsafe {
            let snap = IOPSCopyPowerSourcesInfo();
            if snap.is_null() {
                return None;
            }
            let kind = IOPSGetProvidingPowerSourceType(snap);
            let out = (!kind.is_null()).then(|| {
                let s = (*kind).to_string();
                s.contains("AC")
            });
            CFRelease(snap);
            out
        }
    }
    #[cfg(target_os = "linux")]
    {
        let Ok(entries) = std::fs::read_dir("/sys/class/power_supply") else {
            return None;
        };
        let mut saw_mains = false;
        for entry in entries.flatten() {
            let p = entry.path();
            if std::fs::read_to_string(p.join("type")).is_ok_and(|t| t.trim().eq_ignore_ascii_case("Mains")) {
                saw_mains = true;
                if std::fs::read_to_string(p.join("online")).is_ok_and(|v| v.trim() == "1") {
                    return Some(true);
                }
            }
        }
        saw_mains.then_some(false)
    }
}

#[cfg(windows)]
pub fn schedule_os_shutdown(secs: u32) -> std::result::Result<(), String> {
    let (code, err) = shutdown_exe(&["/s", "/t", &secs.to_string()]).map_err(|e| e.to_string())?;
    if code != 0 {
        return Err(err);
    }
    Ok(())
}

#[cfg(windows)]
pub fn cancel_os_shutdown() -> std::result::Result<(), String> {
    let (code, err) = shutdown_exe(&["/a"]).map_err(|e| e.to_string())?;
    if code != 0 && code != NO_SHUTDOWN_IN_PROGRESS {
        return Err(err);
    }
    Ok(())
}

#[cfg(windows)]
fn shutdown_exe(args: &[&str]) -> std::io::Result<(i32, String)> {
    use std::os::windows::process::CommandExt;
    let root = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| r"C:\Windows".into());
    let out = std::process::Command::new(root.join(r"System32\shutdown.exe"))
        .args(args)
        .creation_flags(0x0800_0000)
        .output()?;
    let text = String::from_utf8_lossy(&out.stderr).trim().to_owned();
    let code = out.status.code().unwrap_or(-1);
    if code != 0 {
        log::warn!("shutdown.exe {} exited {code}: {}", args.join(" "), text.chars().take(300).collect::<String>());
    }
    Ok((code, text))
}

#[cfg(unix)]
static SHUTDOWN_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(target_os = "macos")]
async fn tell_system_events(what: &str) {
    let script = format!(r#"tell application "System Events" to {what}"#);
    let done = tauri::async_runtime::spawn_blocking(move || {
        std::process::Command::new("/usr/bin/osascript").args(["-e", &script]).output()
    })
    .await;
    match done {
        Ok(Ok(o)) if o.status.success() => {}
        Ok(Ok(o)) => log::warn!("System Events refused {what:?}: {}", String::from_utf8_lossy(&o.stderr).trim()),
        Ok(Err(e)) => log::warn!("System Events {what:?} failed: {e}"),
        Err(e) => log::warn!("System Events {what:?} failed: {e}"),
    }
}

#[cfg(target_os = "macos")]
pub fn schedule_os_shutdown(secs: u32) -> std::result::Result<(), String> {
    use std::sync::atomic::Ordering;
    let generation = SHUTDOWN_GEN.fetch_add(1, Ordering::AcqRel) + 1;
    tauri::async_runtime::spawn(async move {
        tell_system_events("get name").await;
        tokio::time::sleep(std::time::Duration::from_secs(u64::from(secs))).await;
        if SHUTDOWN_GEN.load(Ordering::Acquire) == generation {
            tell_system_events("shut down").await;
        }
    });
    Ok(())
}

#[cfg(target_os = "linux")]
pub fn schedule_os_shutdown(secs: u32) -> std::result::Result<(), String> {
    use std::sync::atomic::Ordering;
    let generation = SHUTDOWN_GEN.fetch_add(1, Ordering::AcqRel) + 1;
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(u64::from(secs))).await;
        if SHUTDOWN_GEN.load(Ordering::Acquire) != generation {
            return;
        }
        let dbus_ok = async {
            let conn = zbus::Connection::system().await.ok()?;
            conn.call_method(
                Some("org.freedesktop.login1"),
                "/org/freedesktop/login1",
                Some("org.freedesktop.login1.Manager"),
                "PowerOff",
                &(false,),
            )
            .await
            .ok()
        }
        .await
        .is_some();
        if !dbus_ok {
            let out = host_command("systemctl").arg("poweroff").output();
            if let Err(e) = out {
                log::warn!("Linux shutdown failed: {e}");
            }
        }
    });
    Ok(())
}

#[cfg(unix)]
pub fn cancel_os_shutdown() -> std::result::Result<(), String> {
    SHUTDOWN_GEN.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    Ok(())
}
