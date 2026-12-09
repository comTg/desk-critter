use super::OverlayEvent;
use crate::motion::Point;
use crate::world::{Rect, Window};
use objc2::rc::autoreleasepool;
use objc2_core_foundation::{
    CFArray, CFDictionary, CFNumber, CFRetained, CFString, CFType, CGRect,
};
use objc2_core_graphics::{
    CGPreflightScreenCaptureAccess, CGRectMakeWithDictionaryRepresentation,
    CGWindowListCopyWindowInfo, CGWindowListOption, kCGNullWindowID, kCGWindowAlpha,
    kCGWindowBounds, kCGWindowLayer, kCGWindowNumber, kCGWindowOwnerPID,
};
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, Instant},
};
use winit::event_loop::EventLoopProxy;

const BACKGROUND_PERIOD: Duration = Duration::from_millis(200);
const ATTACHED_PERIOD: Duration = Duration::from_nanos(1_000_000_000 / 30);
const SLOW_QUERY: Duration = Duration::from_millis(4);

enum Request {
    Running(bool),
    Attached(bool),
    FrontWindow(i64),
}

#[derive(Default)]
struct Counts {
    polls: AtomicU64,
    fast_polls: AtomicU64,
}

/// Window list queries wait on WindowServer, so they run on their own thread
/// and the main thread only receives changed snapshots.
pub struct WindowPoller {
    requests: Sender<Request>,
    counts: Arc<Counts>,
    running: bool,
    attached: bool,
}

impl WindowPoller {
    pub fn spawn(
        events: EventLoopProxy<OverlayEvent>,
        track: bool,
        report_first_poll: bool,
        trace: bool,
    ) -> io::Result<Self> {
        let (requests, inbox) = mpsc::channel();
        let counts = Arc::new(Counts::default());
        let worker = Worker {
            events,
            counts: Arc::clone(&counts),
            snapshot: Vec::new(),
            fresh: false,
            track,
            report_first_poll,
            trace,
        };
        thread::Builder::new()
            .name("window-poller".into())
            .spawn(move || worker.run(inbox))?;
        Ok(Self {
            requests,
            counts,
            running: false,
            attached: false,
        })
    }

    pub fn set_running(&mut self, running: bool) {
        if running != self.running {
            self.running = running;
            let _ = self.requests.send(Request::Running(running));
        }
    }

    pub fn set_attached(&mut self, attached: bool) {
        if attached != self.attached {
            self.attached = attached;
            let _ = self.requests.send(Request::Attached(attached));
        }
    }

    /// Replies with `OverlayEvent::FrontWindow`.
    pub fn front_window(&self, pid: i64) {
        let _ = self.requests.send(Request::FrontWindow(pid));
    }

    pub fn counts(&self) -> (u64, u64) {
        (
            self.counts.polls.load(Ordering::Relaxed),
            self.counts.fast_polls.load(Ordering::Relaxed),
        )
    }
}

struct Worker {
    events: EventLoopProxy<OverlayEvent>,
    counts: Arc<Counts>,
    snapshot: Vec<Window>,
    /// The first poll after resuming is sent even if unchanged: it is the new baseline.
    fresh: bool,
    track: bool,
    report_first_poll: bool,
    trace: bool,
}

impl Worker {
    fn run(mut self, inbox: Receiver<Request>) {
        let mut period = BACKGROUND_PERIOD;
        let mut next: Option<Instant> = None;
        loop {
            let request = match next {
                Some(due) => inbox.recv_timeout(due.saturating_duration_since(Instant::now())),
                None => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            let now = Instant::now();
            let reply = match request {
                Ok(Request::Running(running)) => {
                    next = (self.track && running).then_some(now);
                    self.fresh = running;
                    None
                }
                Ok(Request::Attached(attached)) => {
                    period = if attached {
                        ATTACHED_PERIOD
                    } else {
                        BACKGROUND_PERIOD
                    };
                    next = next.map(|due| {
                        if attached {
                            due.min(now + period)
                        } else {
                            now + period
                        }
                    });
                    None
                }
                Ok(Request::FrontWindow(pid)) => Some(OverlayEvent::FrontWindow(
                    autoreleasepool(|_| front_window(pid)).map(|window| window.rect),
                )),
                Err(RecvTimeoutError::Timeout) => {
                    next = next.map(|due| super::advance(due, period, now));
                    self.poll(period).map(OverlayEvent::Windows)
                }
                Err(RecvTimeoutError::Disconnected) => return,
            };
            if let Some(event) = reply
                && self.events.send_event(event).is_err()
            {
                return;
            }
        }
    }

    fn poll(&mut self, period: Duration) -> Option<Vec<Window>> {
        let start = Instant::now();
        let windows = autoreleasepool(|_| visible_windows());
        let spent = start.elapsed();
        if self.trace && spent > SLOW_QUERY {
            println!("window_query ms={:.1}", spent.as_secs_f64() * 1000.0);
        }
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
        self.counts.polls.fetch_add(1, Ordering::Relaxed);
        if period == ATTACHED_PERIOD {
            self.counts.fast_polls.fetch_add(1, Ordering::Relaxed);
        }
        if !std::mem::take(&mut self.fresh) && windows == self.snapshot {
            return None;
        }
        self.snapshot.clone_from(&windows);
        Some(windows)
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
