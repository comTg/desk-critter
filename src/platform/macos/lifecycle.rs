use super::{AppResult, OverlayEvent, PointerView};
use crate::clock::LocalTime;
use crate::motion::Point;
use crate::settings::replace_file;
use crate::world::Rect;
use objc2::{DefinedClass, MainThreadMarker, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationDidChangeScreenParametersNotification,
    NSApplicationPresentationOptions, NSPanel, NSScreen, NSWindowDidChangeScreenNotification,
    NSWorkspace, NSWorkspaceActiveSpaceDidChangeNotification,
    NSWorkspaceDidActivateApplicationNotification, NSWorkspaceDidWakeNotification,
    NSWorkspaceScreensDidSleepNotification, NSWorkspaceScreensDidWakeNotification,
    NSWorkspaceWillSleepNotification,
};
use objc2_foundation::NSNotificationCenter;
use std::{fs, io, path::PathBuf};

pub fn local_time() -> Option<LocalTime> {
    // SAFETY: time and localtime_r write only to the stack values passed to them.
    let fields = unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut fields: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&now, &mut fields).is_null() {
            return None;
        }
        fields
    };
    LocalTime::new(
        u16::try_from(fields.tm_year + 1900).ok()?,
        u8::try_from(fields.tm_mon + 1).ok()?,
        u8::try_from(fields.tm_mday).ok()?,
        u8::try_from(fields.tm_hour).ok()?,
        u8::try_from(fields.tm_min).ok()?,
    )
}

pub fn displays(mtm: MainThreadMarker) -> Option<(f64, Vec<Rect>)> {
    let screens = NSScreen::screens(mtm);
    let top = screens.firstObject()?.frame().max().y;
    let rects = screens
        .iter()
        .map(|screen| {
            let visible = screen.visibleFrame();
            Rect::from_origin_size(
                Point::new(visible.origin.x, top - visible.max().y),
                Point::new(visible.size.width, visible.size.height),
            )
        })
        .collect();
    Some((top, rects))
}

pub fn fullscreen(mtm: MainThreadMarker) -> bool {
    let options = NSApplication::sharedApplication(mtm).currentSystemPresentationOptions();
    options.contains(NSApplicationPresentationOptions::FullScreen)
        || options.contains(
            NSApplicationPresentationOptions::HideDock
                | NSApplicationPresentationOptions::HideMenuBar,
        )
}

pub fn frontmost_pid() -> Option<i64> {
    NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .map(|app| i64::from(app.processIdentifier()))
}

/// Queries WindowServer on the calling thread; only for moments before or outside motion.
pub fn fullscreen_geometry(mtm: MainThreadMarker) -> bool {
    frontmost_pid()
        .and_then(super::windows::front_window)
        .is_some_and(|window| covers_display(mtm, window.rect))
}

pub fn covers_display(mtm: MainThreadMarker, rect: Rect) -> bool {
    let screens = NSScreen::screens(mtm);
    let Some(main) = screens.firstObject() else {
        return false;
    };
    let main_top = main.frame().max().y;
    screens.iter().any(|screen| {
        let frame = screen.frame();
        (rect.left - frame.min().x).abs() <= 2.0
            && (rect.top - (main_top - frame.max().y)).abs() <= 2.0
            && (rect.right - frame.max().x).abs() <= 2.0
            && (rect.bottom - (main_top - frame.min().y)).abs() <= 2.0
    })
}

pub fn observe(view: &PointerView, panel: &NSPanel) {
    let workspace = NSWorkspace::sharedWorkspace().notificationCenter();
    let app = NSNotificationCenter::defaultCenter();
    // SAFETY: PointerView implements each selector with a single notification argument.
    // Overlay unregisters the view before either the panel or observer can be destroyed.
    unsafe {
        for name in [
            NSWorkspaceActiveSpaceDidChangeNotification,
            NSWorkspaceDidActivateApplicationNotification,
        ] {
            workspace.addObserver_selector_name_object(view, sel!(critterSpace:), Some(name), None);
        }
        for name in [
            NSWorkspaceWillSleepNotification,
            NSWorkspaceScreensDidSleepNotification,
        ] {
            workspace.addObserver_selector_name_object(view, sel!(critterSleep:), Some(name), None);
        }
        for name in [
            NSWorkspaceDidWakeNotification,
            NSWorkspaceScreensDidWakeNotification,
        ] {
            workspace.addObserver_selector_name_object(view, sel!(critterWake:), Some(name), None);
        }
        app.addObserver_selector_name_object(
            view,
            sel!(critterDisplays:),
            Some(NSApplicationDidChangeScreenParametersNotification),
            None,
        );
        app.addObserver_selector_name_object(
            view,
            sel!(critterPanelScreen:),
            Some(NSWindowDidChangeScreenNotification),
            Some(panel),
        );
    }
}

pub fn unobserve(view: &PointerView) {
    // SAFETY: the view is retained by the panel and still registered.
    unsafe {
        NSWorkspace::sharedWorkspace()
            .notificationCenter()
            .removeObserver(view);
        NSNotificationCenter::defaultCenter().removeObserver(view);
    }
}

pub fn power_event(view: &PointerView, sleeping: bool) {
    let _ = view
        .ivars()
        .events
        .send_event(OverlayEvent::Power(sleeping));
}

fn home() -> io::Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("HOME is unavailable"))
}

pub fn config_path() -> io::Result<PathBuf> {
    Ok(home()?.join("Library/Application Support/desk-critter/settings.toml"))
}

pub fn set_login(enabled: bool) -> AppResult<()> {
    let label = "com.desktops.desk-critter";
    let path = home()?
        .join("Library/LaunchAgents")
        .join(format!("{label}.plist"));
    if !enabled {
        return match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.into()),
        };
    }
    let executable = std::env::current_exe()?;
    let executable = executable
        .to_str()
        .ok_or("application path is not UTF-8")?
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{label}</string>
    <key>ProgramArguments</key>
    <array><string>{executable}</string></array>
    <key>RunAtLoad</key>
    <true/>
    <key>LimitLoadToSessionType</key>
    <string>Aqua</string>
</dict>
</plist>
"#
    );
    replace_file(&path, plist.as_bytes())?;
    Ok(())
}
