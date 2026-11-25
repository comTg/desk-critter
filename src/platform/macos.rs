use crate::animation::{Action, Animator, MAX_JOINTS};
use crate::model::{Asset, PLACEHOLDER, Pet};
use crate::motion::{Mode, PET_HEIGHT, Point, Track, WINDOW_SIZE};
use crate::render::Renderer;
use glam::Mat4;
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained, sel,
};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSEvent, NSPanel, NSScreen, NSStatusWindowLevel, NSView,
    NSWindowAnimationBehavior, NSWindowCollectionBehavior, NSWindowOcclusionState,
    NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSRunLoop, NSRunLoopCommonModes, NSSize, ns_string};
use objc2_quartz_core::{
    CACurrentMediaTime, CADisplayLink, CAFrameRateRange, CAMetalLayer, CATransaction,
};
use std::{
    cell::RefCell,
    error::Error,
    path::PathBuf,
    rc::{Rc, Weak},
    time::{Duration, Instant},
};
use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS},
    window::WindowId,
};

const USAGE: &str = "Usage: desk-critter [--mode 60|200|800|idle|still|demo] [--model PATH.glb] [--hide-after SECONDS] [--duration SECONDS]";
const POINTER_PERIOD: Duration = Duration::from_nanos(1_000_000_000 / 30);
const EDGE_MARGIN: Point = Point::new(74.1, PET_HEIGHT as f64 * 0.5 + 18.0);
const DEMO_CLIP_SECONDS: f64 = 2.0;
const PREVIEW_YAW: f32 = 0.25;

type AppResult<T> = Result<T, Box<dyn Error>>;
type SharedOverlay = RefCell<Option<Overlay>>;

pub fn run() -> AppResult<()> {
    let Some(options) = Options::parse()? else {
        println!("{USAGE}");
        return Ok(());
    };
    let event_loop = EventLoop::<OverlayEvent>::with_user_event()
        .with_activation_policy(ActivationPolicy::Accessory)
        .with_activate_ignoring_other_apps(false)
        .with_default_menu(false)
        .build()?;
    let mut app = App {
        options,
        proxy: event_loop.create_proxy(),
        overlay: Rc::new(SharedOverlay::default()),
        error: None,
    };
    event_loop.run_app(&mut app)?;
    app.error.map_or(Ok(()), Err)
}

struct Options {
    mode: Mode,
    model: Option<PathBuf>,
    hide_after: Option<Duration>,
    duration: Option<Duration>,
}

impl Options {
    fn parse() -> AppResult<Option<Self>> {
        let mut options = Self {
            mode: Mode::Walk(200),
            model: None,
            hide_after: None,
            duration: None,
        };
        let mut args = std::env::args_os().skip(1);
        while let Some(flag) = args.next() {
            if flag == "--help" || flag == "-h" {
                return Ok(None);
            }
            let value = args.next().ok_or(USAGE)?;
            match flag.to_str() {
                Some("--mode") => {
                    options.mode = match value.to_str().ok_or(USAGE)? {
                        "60" => Mode::Walk(60),
                        "200" => Mode::Walk(200),
                        "800" => Mode::Walk(800),
                        "idle" => Mode::Idle,
                        "still" => Mode::Still,
                        "demo" => Mode::Demo,
                        _ => return Err(USAGE.into()),
                    }
                }
                Some("--model") => options.model = Some(value.into()),
                Some("--duration" | "--hide-after") => {
                    let seconds = value
                        .to_str()
                        .ok_or(USAGE)?
                        .parse::<u32>()
                        .map_err(|_| USAGE)?;
                    let time = Some(Duration::from_secs(u64::from(seconds)));
                    if flag == "--duration" {
                        options.duration = time;
                    } else {
                        options.hide_after = time;
                    }
                }
                _ => return Err(USAGE.into()),
            }
        }
        Ok(Some(options))
    }
}

#[derive(Clone, Copy)]
enum OverlayEvent {
    Down(NSPoint),
    Up(NSPoint),
    RenderFailed(&'static str),
}

struct ViewState {
    events: EventLoopProxy<OverlayEvent>,
    overlay: Weak<SharedOverlay>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ViewState]
    struct PointerView;

    impl PointerView {
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: &NSEvent) -> bool {
            true
        }

        #[unsafe(method(displayFrame:))]
        fn display_frame(&self, link: &CADisplayLink) {
            let Some(shared) = self.ivars().overlay.upgrade() else { return };
            // AppKit can call back during a window update. Let that update complete.
            let Ok(mut shared) = shared.try_borrow_mut() else { return };
            let Some(overlay) = shared.as_mut().filter(|overlay| overlay.uses_display_link()) else { return };
            let elapsed = (link.targetTimestamp() - overlay.media_start).max(0.0);
            if let Err(error) = overlay.present(elapsed) {
                link.setPaused(true);
                let _ = self.ivars().events.send_event(OverlayEvent::RenderFailed(error));
            }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            self.send(event, OverlayEvent::Down);
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, event: &NSEvent) {
            self.send(event, OverlayEvent::Up);
        }
    }
);

impl PointerView {
    fn new(mtm: MainThreadMarker, state: ViewState, bounds: NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(state);
        // SAFETY: ivars are initialized and the initializer belongs to NSView.
        unsafe { msg_send![super(this), initWithFrame: bounds] }
    }

    fn send(&self, event: &NSEvent, kind: fn(NSPoint) -> OverlayEvent) {
        if let Some(window) = self.window() {
            let location = window.convertPointToScreen(event.locationInWindow());
            let _ = self.ivars().events.send_event(kind(location));
        }
    }
}

struct App {
    options: Options,
    proxy: EventLoopProxy<OverlayEvent>,
    overlay: Rc<SharedOverlay>,
    error: Option<Box<dyn Error>>,
}

impl ApplicationHandler<OverlayEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.overlay.borrow().is_none() {
            let view_state = ViewState {
                events: self.proxy.clone(),
                overlay: Rc::downgrade(&self.overlay),
            };
            match Overlay::new(&self.options, view_state) {
                Ok(overlay) => *self.overlay.borrow_mut() = Some(overlay),
                Err(error) => {
                    self.error = Some(error);
                    event_loop.exit();
                }
            }
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: OverlayEvent) {
        if let OverlayEvent::RenderFailed(error) = event {
            self.error = Some(error.into());
            event_loop.exit();
            return;
        }
        let mut overlay = self.overlay.borrow_mut();
        let Some(overlay) = overlay.as_mut().filter(|overlay| !overlay.hidden) else {
            return;
        };
        match event {
            OverlayEvent::Down(location) => overlay.pointer_down(location),
            OverlayEvent::Up(location) => overlay.pointer_up(location),
            OverlayEvent::RenderFailed(_) => unreachable!(),
        }
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let mut overlay = self.overlay.borrow_mut();
        let Some(overlay) = overlay.as_mut() else {
            return;
        };
        let now = Instant::now();
        let elapsed = now - overlay.started;
        if self
            .options
            .duration
            .is_some_and(|duration| elapsed >= duration)
        {
            println!(
                "frames={} pointer_polls={} hidden={}",
                overlay.frames, overlay.polls, overlay.hidden
            );
            event_loop.exit();
            return;
        }
        if !overlay.hidden && self.options.hide_after.is_some_and(|time| elapsed >= time) {
            overlay.hide();
            println!(
                "hidden at frames={} pointer_polls={}",
                overlay.frames, overlay.polls
            );
        }
        let mut deadline = self.options.duration.map(|time| overlay.started + time);
        if !overlay.hidden {
            if let Err(error) = overlay.tick(now) {
                self.error = Some(error);
                event_loop.exit();
                return;
            }
            deadline = [
                deadline,
                self.options.hide_after.map(|time| overlay.started + time),
                (!overlay.uses_display_link()).then_some(overlay.next_frame),
                Some(overlay.next_pointer),
            ]
            .into_iter()
            .flatten()
            .min();
        }
        event_loop.set_control_flow(deadline.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }
}

struct Overlay {
    // The surface is dropped before the retained Core Animation layer and its panel.
    renderer: Renderer<'static>,
    pet: Pet,
    animator: Animator,
    presented_pose: [Mat4; MAX_JOINTS],
    pose_time: f64,
    still_pose_time: Option<f64>,
    last_demo_clip: Option<usize>,
    layer: Retained<CAMetalLayer>,
    panel: Retained<NSPanel>,
    display_link: Option<Retained<CADisplayLink>>,
    media_start: f64,
    main_top: f64,
    refresh_hz: u32,
    track: Track,
    center: Point,
    viewport: Point,
    last_still_frame: Option<(Point, f64)>,
    drag_offset: Option<Point>,
    mode: Mode,
    started: Instant,
    next_frame: Instant,
    next_pointer: Instant,
    hidden: bool,
    frames: u64,
    polls: u64,
}

impl Overlay {
    fn new(options: &Options, view_state: ViewState) -> AppResult<Self> {
        let mode = options.mode;
        let external = options.model.as_ref().map(std::fs::read).transpose()?;
        let asset = Asset::from_glb(external.as_deref().unwrap_or(PLACEHOLDER))?;
        let mtm = MainThreadMarker::new().ok_or("AppKit requires the main thread")?;
        let screen = NSScreen::screens(mtm)
            .firstObject()
            .ok_or("no display available")?;
        let main_top = screen.frame().max().y;
        let visible = screen.visibleFrame();
        let track = Track {
            center: Point::new(visible.mid().x, main_top - visible.mid().y),
            straight: (visible.size.width - WINDOW_SIZE - 160.0).clamp(1.0, 640.0),
            radius: ((visible.size.height - WINDOW_SIZE) / 2.0).clamp(1.0, 76.0),
        };
        let center = if matches!(mode, Mode::Walk(_)) {
            track.position(0.0)
        } else {
            track.center
        };
        // Cover the scripted route with a local viewport, so animation is presented
        // as one update. A drag can still reposition it when approaching the edge.
        let viewport = if matches!(mode, Mode::Walk(_)) {
            Point::new(
                (track.straight + 2.0 * (track.radius + EDGE_MARGIN.x + 6.0))
                    .ceil()
                    .max(WINDOW_SIZE),
                (2.0 * (track.radius + EDGE_MARGIN.y + 6.0))
                    .ceil()
                    .max(WINDOW_SIZE),
            )
        } else {
            Point::new(WINDOW_SIZE, WINDOW_SIZE)
        };
        let scale = screen.backingScaleFactor();
        let origin = centered_origin(track.center, viewport, scale);
        let size = NSSize::new(viewport.x, viewport.y);
        let frame = NSRect::new(
            NSPoint::new(origin.x, main_top - origin.y - viewport.y),
            size,
        );
        let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(mtm),
            frame,
            NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            NSBackingStoreType::Buffered,
            false,
        );
        panel.setTitle(ns_string!("Desk Critter"));
        panel.setHidesOnDeactivate(false);
        panel.setBecomesKeyOnlyIfNeeded(true);
        panel.setFloatingPanel(true);
        panel.setLevel(NSStatusWindowLevel);
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setHasShadow(false);
        panel.setMovable(false);
        panel.setIgnoresMouseEvents(true);
        panel.setAnimationBehavior(NSWindowAnimationBehavior::None);
        let mut behavior = NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::IgnoresCycle;
        if objc2::available!(macos = 13.0) {
            behavior |= NSWindowCollectionBehavior::CanJoinAllApplications;
        }
        panel.setCollectionBehavior(behavior);
        let layer = CAMetalLayer::new();
        layer.setOpaque(false);
        layer.setContentsScale(scale);
        let view = PointerView::new(mtm, view_state, NSRect::new(NSPoint::ZERO, size));
        view.setLayer(Some(&layer));
        view.setWantsLayer(true);
        panel.setContentView(Some(&view));

        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = wgpu::Backends::METAL;
        let instance = wgpu::Instance::new(descriptor);
        // SAFETY: the main-thread CAMetalLayer pointer stays valid until after the surface drops.
        let surface = unsafe {
            instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::CoreAnimationLayer(
                Retained::as_ptr(&layer).cast_mut().cast(),
            ))?
        };
        // wgpu's Metal HAL advertises PostMultiplied for the non-opaque layer.
        // The bit only sets CAMetalLayer.opaque; WindowServer uses premultiplied pixels.
        let renderer = Renderer::new(
            &instance,
            surface,
            pixels(viewport, scale),
            wgpu::CompositeAlphaMode::PostMultiplied,
            &asset,
        )?;
        let pet = asset.pet;
        let action = match mode {
            Mode::Demo => demo_action(&pet, 0.0),
            Mode::Walk(_) => pet.action("walk", true),
            _ => pet.action("idle", true),
        };
        let mut animator = Animator::new(&pet.rig, action);
        let presented_pose = *animator.sample(&pet.rig, 0.0);
        panel.orderFrontRegardless();
        let refresh_hz = screen.maximumFramesPerSecond().max(1) as u32;
        let display_link = if objc2::available!(macos = 14.0) {
            // SAFETY: this selector is declared above on PointerView and accepts a CADisplayLink.
            let link = unsafe { panel.displayLinkWithTarget_selector(&view, sel!(displayFrame:)) };
            set_link_rate(&link, refresh_hz);
            link.setPaused(!matches!(mode, Mode::Walk(_)));
            // SAFETY: attach the link to the main run loop with the AppKit common modes constant.
            unsafe { link.addToRunLoop_forMode(&NSRunLoop::mainRunLoop(), NSRunLoopCommonModes) };
            Some(link)
        } else {
            None
        };
        let now = Instant::now();
        Ok(Self {
            renderer,
            pet,
            animator,
            presented_pose,
            pose_time: 0.0,
            still_pose_time: (mode == Mode::Still).then_some(0.0),
            last_demo_clip: None,
            layer,
            panel,
            display_link,
            media_start: CACurrentMediaTime(),
            main_top,
            refresh_hz,
            track,
            center,
            viewport,
            last_still_frame: None,
            drag_offset: None,
            mode,
            started: now,
            next_frame: now,
            next_pointer: now,
            hidden: false,
            frames: 0,
            polls: 0,
        })
    }

    fn uses_display_link(&self) -> bool {
        self.display_link.is_some()
            && (matches!(self.mode, Mode::Walk(_)) || self.drag_offset.is_some())
    }

    fn hide(&mut self) {
        self.hidden = true;
        self.drag_offset = None;
        if let Some(link) = self.display_link.take() {
            link.invalidate();
        }
        self.panel.setIgnoresMouseEvents(true);
        self.panel.orderOut(None);
    }

    fn pointer_down(&mut self, location: NSPoint) {
        let cursor = self.desktop_point(location);
        if self.hits(cursor) {
            self.drag_offset = Some(cursor - self.center);
            self.mode = Mode::Still;
            self.next_frame = Instant::now();
            if let Some(link) = &self.display_link {
                link.setPaused(false);
            }
        }
    }

    fn pointer_up(&mut self, location: NSPoint) {
        if let Some(offset) = self.drag_offset.take() {
            self.center = self.desktop_point(location) - offset;
            let now = Instant::now();
            self.next_frame = now;
            self.next_pointer = now;
            if let Some(link) = &self.display_link {
                link.setPaused(true);
            }
        }
    }

    fn present(&mut self, elapsed: f64) -> Result<(), &'static str> {
        if let Some(offset) = self.drag_offset {
            self.center = self.desktop_point(NSEvent::mouseLocation()) - offset;
        } else if let Mode::Walk(speed) = self.mode {
            self.center = self.track.position(elapsed * f64::from(speed));
        }
        let elapsed = elapsed.max(self.pose_time);
        let action = match (self.mode, self.drag_offset) {
            (_, Some(_)) => self.pet.action("dangle", true),
            (Mode::Walk(_), _) => self.pet.action("walk", true),
            (Mode::Demo, _) => {
                let action = demo_action(&self.pet, elapsed);
                if self.last_demo_clip != Some(action.clip) {
                    println!(
                        "animation={} elapsed={elapsed:.3}",
                        self.pet.rig.clips[action.clip].name,
                    );
                    self.last_demo_clip = Some(action.clip);
                }
                action
            }
            _ => self.pet.action("idle", true),
        };
        let held_at = self.drag_offset.and_then(|_| self.still_pose_time.take());
        self.animator
            .select(&self.pet.rig, action, elapsed, held_at);
        self.pose_time = elapsed;
        if self.draw(elapsed)? {
            self.frames += 1;
        }
        Ok(())
    }

    fn tick(&mut self, now: Instant) -> AppResult<()> {
        if !self.uses_display_link() && now >= self.next_frame {
            self.present((now - self.started).as_secs_f64())?;
            let active = self.drag_offset.is_some() || self.animator.is_fading();
            let period = self.mode.frame_period(self.refresh_hz, active);
            self.next_frame = advance(self.next_frame, period, now);
        }
        if now >= self.next_pointer {
            let captures = self.drag_offset.is_some()
                || self.hits(self.desktop_point(NSEvent::mouseLocation()));
            if self.panel.ignoresMouseEvents() == captures {
                self.panel.setIgnoresMouseEvents(!captures);
            }
            self.polls += 1;
            self.next_pointer = advance(self.next_pointer, POINTER_PERIOD, now);
        }
        Ok(())
    }

    fn draw(&mut self, elapsed: f64) -> Result<bool, &'static str> {
        let mut origin = self.panel_origin();
        let local = self.center - origin;
        let mut scale = self.panel.backingScaleFactor();
        let can_freeze = self.mode == Mode::Still && self.drag_offset.is_none();
        let frozen = can_freeze && self.still_pose_time.is_some();
        if frozen {
            if !self
                .panel
                .occlusionState()
                .contains(NSWindowOcclusionState::Visible)
            {
                self.last_still_frame = None;
                return Ok(false);
            }
            if self.last_still_frame == Some((local, scale)) {
                return Ok(false);
            }
        }
        let far_edge = self.viewport - EDGE_MARGIN;
        let reposition = local.x < EDGE_MARGIN.x
            || local.x > far_edge.x
            || local.y < EDGE_MARGIN.y
            || local.y > far_edge.y;
        if reposition {
            CATransaction::begin();
            CATransaction::setDisableActions(true);
            self.layer.setPresentsWithTransaction(true);
            let desired = centered_origin(self.center, self.viewport, scale);
            self.panel.setFrameOrigin(NSPoint::new(
                desired.x,
                self.main_top - desired.y - self.viewport.y,
            ));
            origin = self.panel_origin();
            scale = self.panel.backingScaleFactor();
            if let Some(screen) = self.panel.screen() {
                let hz = screen.maximumFramesPerSecond().max(1) as u32;
                if self.refresh_hz != hz {
                    self.refresh_hz = hz;
                    if let Some(link) = &self.display_link {
                        set_link_rate(link, hz);
                    }
                }
            }
        }
        if self.layer.contentsScale() != scale {
            self.layer.setContentsScale(scale);
        }
        let local = self.center - origin;
        let sample_time = self.still_pose_time.unwrap_or(elapsed);
        let palette = self.animator.sample(&self.pet.rig, sample_time);
        let result = self.renderer.draw(
            pixels(self.viewport, scale),
            self.viewport,
            local,
            PREVIEW_YAW,
            &self.pet,
            palette,
        );
        if matches!(result, Ok(true)) {
            self.presented_pose = *palette;
            if can_freeze && !self.animator.is_fading() {
                self.still_pose_time = Some(sample_time);
            }
        }
        self.last_still_frame = (self.still_pose_time.is_some() && matches!(result, Ok(true)))
            .then_some((local, scale));
        if reposition {
            CATransaction::commit();
            self.layer.setPresentsWithTransaction(false);
        }
        result
    }

    fn hits(&self, cursor: Point) -> bool {
        self.pet
            .hits(cursor - self.center, PREVIEW_YAW, &self.presented_pose)
    }

    fn panel_origin(&self) -> Point {
        let frame = self.panel.frame();
        Point::new(frame.origin.x, self.main_top - frame.max().y)
    }

    fn desktop_point(&self, point: NSPoint) -> Point {
        Point::new(point.x, self.main_top - point.y)
    }
}

fn demo_action(pet: &Pet, elapsed: f64) -> Action {
    let clip = (elapsed / DEMO_CLIP_SECONDS) as usize % pet.rig.clips.len();
    Action {
        clip,
        repeat: pet.rig.clips[clip].name != "land",
    }
}

fn advance(deadline: Instant, period: Duration, now: Instant) -> Instant {
    let next = deadline + period;
    if next <= now { now + period } else { next }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        if let Some(link) = self.display_link.take() {
            link.invalidate();
        }
    }
}

fn set_link_rate(link: &CADisplayLink, refresh_hz: u32) {
    let hz = refresh_hz.min(60) as f32;
    link.setPreferredFrameRateRange(CAFrameRateRange {
        minimum: hz,
        maximum: hz,
        preferred: hz,
    });
}

fn centered_origin(center: Point, size: Point, scale: f64) -> Point {
    (center - Point::new(size.x / 2.0, size.y / 2.0)).pixel_aligned(scale)
}

fn pixels(viewport: Point, scale: f64) -> [u32; 2] {
    [
        (viewport.x * scale).round() as u32,
        (viewport.y * scale).round() as u32,
    ]
}
