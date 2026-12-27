use crate::model::MacPermissions;

pub fn macos_permissions() -> MacPermissions {
    #[cfg(not(target_os = "macos"))]
    {
        MacPermissions { screen_recording: true, accessibility: true }
    }
    #[cfg(target_os = "macos")]
    {
        MacPermissions { screen_recording: screen_recording_granted(), accessibility: accessibility_granted() }
    }
}

pub fn request_macos_permission(kind: &str) -> MacPermissions {
    #[cfg(not(target_os = "macos"))]
    {
        let _ = kind;
        macos_permissions()
    }
    #[cfg(target_os = "macos")]
    {
        match kind {
            "screen" | "screenRecording" => {
                request_screen_recording();
                open_system_settings("x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture");
            }
            "accessibility" => {
                request_accessibility();
                open_system_settings("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility");
            }
            _ => {}
        }
        macos_permissions()
    }
}

#[cfg(target_os = "macos")]
pub fn screen_recording_granted() -> bool {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGPreflightScreenCaptureAccess() -> bool;
    }
    unsafe { CGPreflightScreenCaptureAccess() }
}

#[cfg(target_os = "macos")]
fn request_screen_recording() {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGRequestScreenCaptureAccess() -> bool;
    }
    let _ = unsafe { CGRequestScreenCaptureAccess() };
}

#[cfg(target_os = "macos")]
pub fn accessibility_granted() -> bool {
    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn AXIsProcessTrusted() -> bool;
    }
    unsafe { AXIsProcessTrusted() }
}

#[cfg(target_os = "macos")]
fn request_accessibility() {
    use objc2_core_foundation::{
        CFDictionary, CFString, kCFBooleanTrue, kCFTypeDictionaryKeyCallBacks, kCFTypeDictionaryValueCallBacks,
    };
    use std::ffi::c_void;
    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        static kAXTrustedCheckOptionPrompt: *const CFString;
        fn AXIsProcessTrustedWithOptions(options: *const c_void) -> bool;
    }
    unsafe {
        let Some(cf_true) = kCFBooleanTrue else { return };
        if kAXTrustedCheckOptionPrompt.is_null() {
            return;
        }
        let keys = [kAXTrustedCheckOptionPrompt.cast::<c_void>()];
        let vals = [(cf_true as *const objc2_core_foundation::CFBoolean).cast::<c_void>()];
        let dict = CFDictionary::new(
            None,
            keys.as_ptr().cast_mut(),
            vals.as_ptr().cast_mut(),
            1,
            &raw const kCFTypeDictionaryKeyCallBacks,
            &raw const kCFTypeDictionaryValueCallBacks,
        );
        if let Some(d) = dict {
            let _ = AXIsProcessTrustedWithOptions((&*d as *const CFDictionary).cast());
        }
    }
}

#[cfg(target_os = "macos")]
fn open_system_settings(url: &str) {
    let _ = std::process::Command::new("open").arg(url).spawn();
}

#[cfg(target_os = "macos")]
pub fn setup_app_menu(app: &tauri::AppHandle) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
    let app_menu = Submenu::with_items(
        app,
        "RoALT",
        true,
        &[
            &PredefinedMenuItem::about(app, None, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::services(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::hide(app, None)?,
            &PredefinedMenuItem::hide_others(app, None)?,
            &PredefinedMenuItem::show_all(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, MENU_QUIT, tr!("Quit RoALT"), true, Some("Cmd+Q"))?,
        ],
    )?;
    let edit_menu = Submenu::with_items(
        app,
        "Edit",
        true,
        &[
            &PredefinedMenuItem::undo(app, None)?,
            &PredefinedMenuItem::redo(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::cut(app, None)?,
            &PredefinedMenuItem::copy(app, None)?,
            &PredefinedMenuItem::paste(app, None)?,
            &PredefinedMenuItem::select_all(app, None)?,
        ],
    )?;
    let window_menu = Submenu::with_items(
        app,
        "Window",
        true,
        &[
            &PredefinedMenuItem::minimize(app, None)?,
            &PredefinedMenuItem::maximize(app, None)?,
            &PredefinedMenuItem::separator(app)?,
            &PredefinedMenuItem::close_window(app, None)?,
        ],
    )?;
    let menu = Menu::with_items(app, &[&app_menu, &edit_menu, &window_menu])?;
    app.set_menu(menu)?;
    app.on_menu_event(|app, e| {
        if e.id() == MENU_QUIT {
            app.exit(0);
        }
    });
    quit_events::take_over(app);
    Ok(())
}

#[cfg(target_os = "macos")]
const MENU_QUIT: &str = "app-quit";

#[cfg(target_os = "macos")]
mod quit_events {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{AnyThread, DefinedClass, class, define_class, msg_send, sel};
    use objc2_foundation::NSObject;
    use tauri::AppHandle;

    define_class!(
        #[unsafe(super(NSObject))]
        #[name = "RoaltQuitHandler"]
        #[ivars = AppHandle]
        struct QuitHandler;

        impl QuitHandler {
            #[unsafe(method(quit:withReply:))]
            fn quit(&self, _event: &AnyObject, _reply: &AnyObject) {
                self.ivars().exit(0);
            }
        }
    );

    pub fn take_over(app: &AppHandle) {
        let handler = QuitHandler::alloc().set_ivars(app.clone());
        unsafe {
            let handler: Retained<QuitHandler> = msg_send![super(handler), init];
            let manager: Retained<AnyObject> = msg_send![class!(NSAppleEventManager), sharedAppleEventManager];
            let _: () = msg_send![
                &*manager,
                setEventHandler: &*handler,
                andSelector: sel!(quit:withReply:),
                forEventClass: u32::from_be_bytes(*b"aevt"),
                andEventID: u32::from_be_bytes(*b"quit"),
            ];
            std::mem::forget(handler);
        }
    }
}
