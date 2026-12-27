#[cfg(target_os = "linux")]
use super::host_command;

pub fn alert_error(message: &str) {
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
        unsafe {
            MessageBoxW(None, &windows::core::HSTRING::from(message), windows::core::w!("RoALT"), MB_ICONERROR | MB_OK)
        };
    }
    #[cfg(target_os = "macos")]
    {
        macos_alert(message, true, false);
    }
    #[cfg(target_os = "linux")]
    {
        linux_alert(message, false);
    }
}

pub fn confirm_warning(message: &str) -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{IDYES, MB_ICONWARNING, MB_YESNO, MessageBoxW};
        unsafe {
            MessageBoxW(
                None,
                &windows::core::HSTRING::from(message),
                windows::core::w!("RoALT"),
                MB_ICONWARNING | MB_YESNO,
            ) == IDYES
        }
    }
    #[cfg(target_os = "macos")]
    {
        macos_alert(message, false, true)
    }
    #[cfg(target_os = "linux")]
    {
        linux_alert(message, true)
    }
}

#[cfg(target_os = "linux")]
fn linux_alert(message: &str, confirm: bool) -> bool {
    let zenity = if confirm {
        host_command("zenity").args(["--question", "--title=RoALT", "--no-markup", "--text", message]).status()
    } else {
        host_command("zenity").args(["--error", "--title=RoALT", "--no-markup", "--text", message]).status()
    };
    if let Ok(s) = zenity {
        return s.success();
    }
    let kdialog = if confirm {
        host_command("kdialog").args(["--title", "RoALT", "--warningyesno", message]).status()
    } else {
        host_command("kdialog").args(["--title", "RoALT", "--error", message]).status()
    };
    if let Ok(s) = kdialog {
        return s.success();
    }
    log::error!("RoALT alert: {message}");
    false
}

#[cfg(target_os = "macos")]
fn macos_alert(message: &str, critical: bool, confirm: bool) -> bool {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSAlertStyle};
    use objc2_foundation::NSString;

    let Some(mtm) = MainThreadMarker::new() else {
        log::error!("alert (non-main thread): {message}");
        return false;
    };
    let alert = NSAlert::new(mtm);
    alert.setAlertStyle(if critical { NSAlertStyle::Critical } else { NSAlertStyle::Warning });
    alert.setMessageText(&NSString::from_str("RoALT"));
    alert.setInformativeText(&NSString::from_str(message));
    if confirm {
        alert.addButtonWithTitle(&NSString::from_str("Yes"));
        alert.addButtonWithTitle(&NSString::from_str("No"));
    } else {
        alert.addButtonWithTitle(&NSString::from_str("OK"));
    }
    alert.runModal() == NSAlertFirstButtonReturn
}
