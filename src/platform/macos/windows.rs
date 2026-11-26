use crate::motion::Point;
use crate::world::{Rect, Window};
use objc2_core_foundation::{
    CFArray, CFDictionary, CFNumber, CFRetained, CFString, CFType, CGRect,
};
use objc2_core_graphics::{
    CGPreflightScreenCaptureAccess, CGRectMakeWithDictionaryRepresentation,
    CGWindowListCopyWindowInfo, CGWindowListOption, kCGNullWindowID, kCGWindowAlpha,
    kCGWindowBounds, kCGWindowLayer, kCGWindowNumber, kCGWindowOwnerPID,
};
use std::time::{Duration, Instant};

const BACKGROUND_PERIOD: Duration = Duration::from_millis(200);
const ATTACHED_PERIOD: Duration = Duration::from_nanos(1_000_000_000 / 30);

pub struct WindowTracker {
    pub next: Instant,
    pub snapshot: Vec<Window>,
    pub polls: u64,
    pub fast_polls: u64,
    period: Duration,
    report_first_poll: bool,
}

impl WindowTracker {
    pub fn new(now: Instant, report_first_poll: bool) -> Self {
        Self {
            next: now,
            snapshot: Vec::new(),
            polls: 0,
            fast_polls: 0,
            period: BACKGROUND_PERIOD,
            report_first_poll,
        }
    }

    pub fn set_attached(&mut self, now: Instant, attached: bool) {
        let period = if attached {
            ATTACHED_PERIOD
        } else {
            BACKGROUND_PERIOD
        };
        if period != self.period {
            self.next = if attached {
                self.next.min(now + period)
            } else {
                now + period
            };
            self.period = period;
        }
    }

    pub fn poll_if_due(&mut self, now: Instant) -> bool {
        if now < self.next {
            return false;
        }
        let windows = visible_windows();
        if self.report_first_poll {
            println!(
                "screen_capture_allowed={} foreign_windows={}",
                CGPreflightScreenCaptureAccess(),
                windows.len()
            );
            for window in &windows {
                println!("window_id={} rect={:?}", window.id, window.rect);
            }
            self.report_first_poll = false;
        }
        self.polls += 1;
        self.fast_polls += u64::from(self.period == ATTACHED_PERIOD);
        self.next = super::advance(self.next, self.period, now);
        if windows == self.snapshot {
            return false;
        }
        self.snapshot = windows;
        true
    }
}

fn window_list() -> Option<CFRetained<CFArray<CFDictionary>>> {
    let options =
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    let list = CGWindowListCopyWindowInfo(options, kCGNullWindowID)?;
    // SAFETY: Core Graphics returns an immutable CFArray of window dictionaries.
    Some(unsafe { CFRetained::cast_unchecked(list) })
}

fn visible_windows() -> Vec<Window> {
    let Some(list) = window_list() else {
        return Vec::new();
    };
    let own_pid = i64::from(std::process::id());
    list.iter()
        .filter_map(|entry| parse(&entry, |pid| pid != own_pid))
        .collect()
}

pub fn front_window(pid: i64) -> Option<Window> {
    window_list()?
        .iter()
        .find_map(|entry| parse(&entry, |owner| owner == pid))
}

fn parse(entry: &CFDictionary, include_pid: impl FnOnce(i64) -> bool) -> Option<Window> {
    // SAFETY: The window dictionary uses documented CFString keys and CF value objects.
    let entry = unsafe { entry.cast_unchecked::<CFString, CFType>() };
    let number = |key| entry.get(key)?.downcast::<CFNumber>().ok();
    // SAFETY: Core Graphics exports these immutable, non-null dictionary keys.
    let (pid, layer, alpha, id, bounds) = unsafe {
        (
            kCGWindowOwnerPID,
            kCGWindowLayer,
            kCGWindowAlpha,
            kCGWindowNumber,
            kCGWindowBounds,
        )
    };
    if !include_pid(number(pid)?.as_i64()?)
        || number(layer)?.as_i32()? != 0
        || number(alpha)?.as_f64()? <= 0.0
    {
        return None;
    }
    let id = u32::try_from(number(id)?.as_i64()?).ok()?;
    let bounds = entry.get(bounds)?.downcast::<CFDictionary>().ok()?;
    let mut rect = CGRect::ZERO;
    // SAFETY: kCGWindowBounds stores a CGRect dictionary and rect is writable.
    if !unsafe { CGRectMakeWithDictionaryRepresentation(Some(&bounds), &mut rect) } {
        return None;
    }
    let origin = Point::new(rect.origin.x, rect.origin.y);
    let size = Point::new(rect.size.width, rect.size.height);
    (origin.x.is_finite()
        && origin.y.is_finite()
        && size.x.is_finite()
        && size.y.is_finite()
        && size.x >= 100.0
        && size.y >= 60.0)
        .then(|| Window {
            id,
            rect: Rect::from_origin_size(origin, size),
        })
}
