use super::Event;
use crate::clock::LocalTime;
use crate::motion::Point;
use crate::world::{Rect, Window};
use std::{cell::RefCell, ffi::c_void, io, mem::size_of, ptr};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, HWND, LPARAM, POINT, RECT, SYSTEMTIME, WIN32_ERROR},
    Graphics::{
        Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
        Gdi::{
            EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST,
            MONITORINFO, MonitorFromWindow,
        },
    },
    System::SystemInformation::GetLocalTime,
    UI::{
        Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
        HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
        Shell::{
            QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
        },
        WindowsAndMessaging::*,
    },
};
use winit::event_loop::EventLoopProxy;

#[derive(Clone, Copy, PartialEq)]
pub struct Display {
    pub handle: HMONITOR,
    pub work: Rect,
    pub full: Rect,
    pub scale: f64,
}

pub fn rect(value: RECT) -> Rect {
    Rect {
        left: f64::from(value.left),
        top: f64::from(value.top),
        right: f64::from(value.right),
        bottom: f64::from(value.bottom),
    }
}

pub fn displays() -> Vec<Display> {
    let mut screens = Vec::<Display>::new();
    // SAFETY: the collection lives throughout this synchronous enumeration.
    unsafe {
        EnumDisplayMonitors(
            ptr::null_mut(),
            ptr::null(),
            Some(monitor),
            &mut screens as *mut _ as LPARAM,
        )
    };
    screens.sort_by_key(|screen| u8::from(screen.full.left != 0.0 || screen.full.top != 0.0));
    screens
}

unsafe extern "system" fn monitor(handle: HMONITOR, _: HDC, _: *mut RECT, context: LPARAM) -> i32 {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let (mut x, mut y) = (96, 96);
    // SAFETY: this callback receives a live monitor and the pointer passed by displays().
    unsafe {
        if GetMonitorInfoW(handle, &mut info) != 0 {
            let _ = GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut x, &mut y);
            let screens = &mut *(context as *mut Vec<Display>);
            screens.push(Display {
                handle,
                work: rect(info.rcWork),
                full: rect(info.rcMonitor),
                scale: f64::from(x.max(1)) / 96.0,
            });
        }
    }
    1
}

pub fn local_time() -> Option<LocalTime> {
    let mut now = SYSTEMTIME::default();
    // SAFETY: the system writes the local time to a valid stack variable.
    unsafe { GetLocalTime(&mut now) };
    LocalTime::new(
        now.wYear,
        u8::try_from(now.wMonth).ok()?,
        u8::try_from(now.wDay).ok()?,
        u8::try_from(now.wHour).ok()?,
        u8::try_from(now.wMinute).ok()?,
    )
}

pub fn cursor() -> Point {
    let mut point = POINT::default();
    // SAFETY: the system writes a POINT to a valid stack variable.
    unsafe { GetCursorPos(&mut point) };
    Point::new(f64::from(point.x), f64::from(point.y))
}

fn attr<T: Default>(window: HWND, attribute: u32) -> Option<T> {
    let mut result = T::default();
    // SAFETY: callers select the output type defined for the named DWM attribute.
    let status = unsafe {
        DwmGetWindowAttribute(
            window,
            attribute,
            (&mut result as *mut T).cast::<c_void>(),
            size_of::<T>() as u32,
        )
    };
    (status >= 0).then_some(result)
}

pub fn fullscreen(screens: &[Display]) -> bool {
    let mut state = 0;
    // SAFETY: the shell writes a notification-state integer to a valid stack variable.
    unsafe {
        if SHQueryUserNotificationState(&mut state) >= 0
            && matches!(state, QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE)
        {
            return true;
        }
        let window = GetForegroundWindow();
        if window.is_null() || window == GetShellWindow() || IsIconic(window) != 0 {
            return false;
        }
        let handle = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        let Some(screen) = screens.iter().find(|screen| screen.handle == handle) else {
            return false;
        };
        let Some(bounds) = attr::<RECT>(window, DWMWA_EXTENDED_FRAME_BOUNDS as u32).map(rect)
        else {
            return false;
        };
        // Borderless fullscreen windows cover the full monitor, including its taskbar area.
        (bounds.left - screen.full.left).abs() <= 1.0
            && (bounds.top - screen.full.top).abs() <= 1.0
            && (bounds.right - screen.full.right).abs() <= 1.0
            && (bounds.bottom - screen.full.bottom).abs() <= 1.0
            && GetWindowLongPtrW(window, GWL_STYLE) & WS_CAPTION as isize == 0
    }
}

pub fn windows() -> Vec<Window> {
    let mut windows = Vec::<Window>::new();
    // SAFETY: EnumWindows calls the enumerator synchronously with this collection pointer.
    unsafe { EnumWindows(Some(enumerate), &mut windows as *mut _ as LPARAM) };
    windows
}

unsafe extern "system" fn enumerate(window: HWND, context: LPARAM) -> i32 {
    let mut pid = 0;
    // SAFETY: window is supplied by EnumWindows, and context points to the caller's collection.
    unsafe {
        GetWindowThreadProcessId(window, &mut pid);
        if pid == std::process::id()
            || IsWindowVisible(window) == 0
            || IsIconic(window) != 0
            || GetWindowLongPtrW(window, GWL_EXSTYLE) & WS_EX_TOOLWINDOW as isize != 0
            || attr::<u32>(window, DWMWA_CLOAKED as u32).is_some_and(|cloaked| cloaked != 0)
        {
            return 1;
        }
        if let Some(bounds) = attr::<RECT>(window, DWMWA_EXTENDED_FRAME_BOUNDS as u32).map(rect)
            && bounds.right - bounds.left >= 100.0
            && bounds.bottom - bounds.top >= 60.0
        {
            (&mut *(context as *mut Vec<Window>)).push(Window {
                id: window as usize as u32,
                rect: bounds,
            });
        }
    }
    1
}

thread_local! {
    static EVENTS: RefCell<Option<(EventLoopProxy<Event>, bool)>> = const { RefCell::new(None) };
}

pub struct WindowHooks(Vec<HWINEVENTHOOK>);

impl WindowHooks {
    pub fn new(proxy: EventLoopProxy<Event>) -> io::Result<Self> {
        EVENTS.with_borrow_mut(|events| *events = Some((proxy, false)));
        let mut hooks = Self(Vec::new());
        for (first, last) in [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            (EVENT_OBJECT_DESTROY, EVENT_OBJECT_REORDER),
            (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
            (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
        ] {
            // SAFETY: out-of-context callbacks run on the installing event-loop thread.
            let hook = unsafe {
                SetWinEventHook(
                    first,
                    last,
                    ptr::null_mut(),
                    Some(window_changed),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                )
            };
            if hook.is_null() {
                return Err(io::Error::last_os_error());
            }
            hooks.0.push(hook);
        }
        Ok(hooks)
    }

    pub fn read(&self) -> Vec<Window> {
        EVENTS.with_borrow_mut(|events| {
            if let Some((_, pending)) = events {
                *pending = false;
            }
        });
        windows()
    }
}

impl Drop for WindowHooks {
    fn drop(&mut self) {
        EVENTS.with_borrow_mut(|events| *events = None);
        for &hook in &self.0 {
            // SAFETY: each hook was installed by this object on the current thread.
            unsafe { UnhookWinEvent(hook) };
        }
    }
}

unsafe extern "system" fn window_changed(
    _: HWINEVENTHOOK,
    event: u32,
    window: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    if object != OBJID_WINDOW || child != 0 || window.is_null() {
        return;
    }
    EVENTS.with_borrow_mut(|events| {
        if let Some((proxy, pending)) = events
            && (!*pending || event == EVENT_SYSTEM_FOREGROUND)
        {
            *pending = proxy.send_event(Event::WindowsChanged).is_ok();
        }
    });
}

pub fn status(code: WIN32_ERROR) -> io::Result<()> {
    if code == 0 || code == ERROR_FILE_NOT_FOUND {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code as i32))
    }
}
