mod dialogs;
mod files;
mod macos;
mod power;
mod system_info;

#[cfg(target_os = "linux")]
use std::path::PathBuf;

use crate::model::{PlatformCaps, PlatformOs};

pub use dialogs::{alert_error, confirm_warning};
#[cfg(unix)]
pub use files::home_dir;
pub use files::{default_data_dir, open_pinned_read, restrict_path, self_exe};
#[cfg(target_os = "macos")]
pub use macos::{accessibility_granted, screen_recording_granted, setup_app_menu};
pub use macos::{macos_permissions, request_macos_permission};
pub use power::{cancel_os_shutdown, on_ac_power, schedule_os_shutdown};
#[cfg(target_os = "linux")]
pub use system_info::linux_setup;
pub use system_info::{cpu_brand, local_now, os_version_line, system_language};

pub fn caps() -> PlatformCaps {
    #[cfg(windows)]
    {
        PlatformCaps {
            os: PlatformOs::Windows,
            multi_instance: true,
            live_previews: true,
            overlay_thumbs: true,
            window_control: true,
            window_min_resize: true,
            anti_afk: true,
            remote_input: true,
            cpu_hard_cap: true,
            eco_mode: true,
            core_affinity: true,
            cpus: crate::instances::limits::cpus(),
            memory_trim: true,
            per_client_mute: true,
            frame_timing: true,
            gpu_lanes: true,
            bandwidth_limit: true,
            mods: true,
            ram_import: true,
            os_biometric: true,
            os_keyring: true,
            spend_lock_strict: true,
            desktop_shortcuts: true,
            jump_list: true,
            system_shutdown: true,
            boot_checks: true,
            launch_card: true,
            global_hotkeys: true,
        }
    }
    #[cfg(target_os = "macos")]
    {
        PlatformCaps {
            os: PlatformOs::Macos,
            multi_instance: true,
            live_previews: true,
            overlay_thumbs: false,
            window_control: true,
            window_min_resize: false,
            anti_afk: true,
            remote_input: true,
            cpu_hard_cap: false,
            eco_mode: true,
            core_affinity: false,
            cpus: crate::instances::limits::cpus(),
            memory_trim: false,
            per_client_mute: false,
            frame_timing: false,
            gpu_lanes: false,
            bandwidth_limit: false,
            mods: false,
            ram_import: false,
            os_biometric: true,
            os_keyring: true,
            spend_lock_strict: false,
            desktop_shortcuts: true,
            jump_list: false,
            system_shutdown: true,
            boot_checks: false,
            launch_card: false,
            global_hotkeys: true,
        }
    }
    #[cfg(target_os = "linux")]
    {
        let set = |name: &str| std::env::var_os(name).is_some_and(|v| !v.is_empty());
        let windows = set("DISPLAY") && !set("HYPRLAND_INSTANCE_SIGNATURE") && !set("SWAYSOCK");
        let wayland = set("WAYLAND_DISPLAY");
        PlatformCaps {
            os: PlatformOs::Linux,
            multi_instance: true,
            live_previews: windows,
            overlay_thumbs: false,
            window_control: windows,
            window_min_resize: false,
            anti_afk: windows,
            remote_input: windows,
            cpu_hard_cap: false,
            eco_mode: true,
            core_affinity: true,
            cpus: crate::instances::limits::cpus(),
            memory_trim: false,
            per_client_mute: true,
            frame_timing: false,
            gpu_lanes: false,
            bandwidth_limit: false,
            mods: false,
            ram_import: false,
            os_biometric: false,
            os_keyring: crate::vault::os_keyring_available(),
            spend_lock_strict: false,
            desktop_shortcuts: true,
            jump_list: false,
            system_shutdown: true,
            boot_checks: false,
            launch_card: false,
            global_hotkeys: !wayland,
        }
    }
}

#[cfg(target_os = "linux")]
pub fn tray_visible() -> bool {
    let watcher = async {
        let conn = zbus::Connection::session().await?;
        zbus::fdo::DBusProxy::new(&conn)
            .await?
            .name_has_owner("org.kde.StatusNotifierWatcher".try_into()?)
            .await
            .map_err(zbus::Error::from)
    };
    tauri::async_runtime::block_on(async { tokio::time::timeout(std::time::Duration::from_secs(1), watcher).await })
        .is_ok_and(|r: zbus::Result<bool>| r.unwrap_or(false))
}

#[cfg(not(target_os = "linux"))]
pub fn tray_visible() -> bool {
    true
}

#[cfg(target_os = "linux")]
pub fn host_command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    let mut cmd = std::process::Command::new(program);
    for (name, value) in host_env(std::env::vars_os().collect()) {
        match value {
            Some(v) => cmd.env(name, v),
            None => cmd.env_remove(name),
        };
    }
    cmd
}

#[cfg(target_os = "linux")]
type EnvVar<T> = (std::ffi::OsString, T);

#[cfg(target_os = "linux")]
fn host_env(vars: Vec<EnvVar<std::ffi::OsString>>) -> Vec<EnvVar<Option<std::ffi::OsString>>> {
    const SET_BY_ROALT: [(&str, &str); 4] = [
        ("ROALT_SET_GDK_BACKEND", "GDK_BACKEND"),
        ("ROALT_SET_WEBKIT_DMABUF", "WEBKIT_DISABLE_DMABUF_RENDERER"),
        ("ROALT_SET_WEBKIT_COMPOSITING", "WEBKIT_DISABLE_COMPOSITING_MODE"),
        ("ROALT_SET_LIBGL_SW", "LIBGL_ALWAYS_SOFTWARE"),
    ];
    const SET_BY_APPIMAGE: [&str; 6] = ["APPDIR", "APPIMAGE", "ARGV0", "OWD", "GDK_BACKEND", "GTK_THEME"];
    let has = |name: &str| vars.iter().any(|(n, _)| n == name);
    let mut gone: Vec<&str> =
        SET_BY_ROALT.into_iter().filter(|(mark, _)| has(mark)).flat_map(|(mark, name)| [mark, name]).collect();
    let image = vars.iter().find(|(n, v)| n == "APPDIR" && !v.is_empty()).map(|(_, v)| PathBuf::from(v));
    if image.is_some() {
        gone.extend(SET_BY_APPIMAGE);
    }
    let mut out = Vec::new();
    for (name, value) in &vars {
        if gone.iter().any(|g| name == g) {
            out.push((name.clone(), None));
            continue;
        }
        let Some(image) = &image else { continue };
        let parts: Vec<PathBuf> = std::env::split_paths(value).collect();
        let kept: Vec<&PathBuf> = parts.iter().filter(|p| !p.starts_with(image)).collect();
        if kept.len() == parts.len() {
            continue;
        }
        let left = std::env::join_paths(kept).ok().filter(|v| !v.is_empty());
        out.push((name.clone(), left));
    }
    out
}
