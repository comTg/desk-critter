mod windows;

use crate::animation::{Action, Animator, MAX_JOINTS};
use crate::behavior::{self, Critter, Input, State};
use crate::model::{Asset, PLACEHOLDER, Pet};
use crate::motion::{Mode, PET_HEIGHT, Point, Track, WINDOW_SIZE};
use crate::render::{Renderer, Viewport};
use crate::world::{Rect, SurfaceId, World};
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
    collections::VecDeque,
    error::Error,
    path::PathBuf,
    rc::{Rc, Weak},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::WindowTracker;
use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS},
    window::WindowId,
};

const USAGE: &str = "Usage: desk-critter [--mode pet|desktop|60|200|800|idle|still|demo] [--seed INTEGER] [--trace] [--probe-windows] [--model PATH.glb] [--hide-after SECONDS] [--duration SECONDS]";
const POINTER_PERIOD: Duration = Duration::from_nanos(1_000_000_000 / 30);
const EDGE_MARGIN: Point = Point::new(74.1, PET_HEIGHT as f64 * 0.5 + 18.0);
const DEMO_CLIP_SECONDS: f64 = 2.0;
const PREVIEW_YAW: f32 = 0.25;
const THROW_SAMPLE_TIME: Duration = Duration::from_millis(115);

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
    seed: Option<u64>,
    trace: bool,
    probe_windows: bool,
    hide_after: Option<Duration>,
    duration: Option<Duration>,
}

impl Options {
    fn parse() -> AppResult<Option<Self>> {
        let mut options = Self {
            mode: Mode::Pet,
            model: None,
            seed: None,
            trace: false,
            probe_windows: false,
            hide_after: None,
            duration: None,
        };
        let mut args = std::env::args_os().skip(1);
        while let Some(flag) = args.next() {
            if flag == "--help" || flag == "-h" {
                return Ok(None);
            }
            if flag == "--trace" {
                options.trace = true;
                continue;
            }
            if flag == "--probe-windows" {
                options.probe_windows = true;
                continue;
            }
            let value = args.next().ok_or(USAGE)?;
            match flag.to_str() {
                Some("--mode") => {
                    options.mode = match value.to_str().ok_or(USAGE)? {
                        "pet" => Mode::Pet,
                        "desktop" => Mode::Desktop,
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
                Some("--seed") => {
                    options.seed = Some(value.to_str().ok_or(USAGE)?.parse().map_err(|_| USAGE)?);
                }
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
            overlay.report_activity("finished");
            event_loop.exit();
            return;
        }
        if !overlay.hidden && self.options.hide_after.is_some_and(|time| elapsed >= time) {
            overlay.hide();
            overlay.report_activity("hidden");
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
                overlay.tracking.as_ref().map(|tracking| tracking.next),
            ]
            .into_iter()
            .flatten()
            .min();
        }
        event_loop.set_control_flow(deadline.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }
}

struct Simulation {
    screen: Rect,
    world: World,
    critter: Critter,
    elapsed: f64,
    state_since: f64,
    next_trace: f64,
    trace: bool,
}

impl Simulation {
    fn new(screen: Rect, options: &Options) -> Self {
        let seed = options.seed.unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos() as u64
        });
        let world = World::new(screen, &[]);
        let critter = Critter::new(&world, seed);
        if options.trace {
            println!(
                "seed={seed} visible={screen:?} feet_bounds={:?}",
                world.bounds
            );
            trace_state(0.0, critter);
        }
        Self {
            screen,
            world,
            critter,
            elapsed: 0.0,
            state_since: 0.0,
            next_trace: 0.1,
            trace: options.trace,
        }
    }

    fn advance(&mut self, elapsed: f64, input: Input) {
        let previous = self.critter;
        let elapsed = elapsed.max(self.elapsed);
        self.critter = behavior::step(&self.world, previous, elapsed - self.elapsed, input);
        self.elapsed = elapsed;
        let changed = self.critter.state.name() != previous.state.name();
        if changed {
            self.state_since = elapsed;
        }
        if self.trace
            && (changed
                || self.critter.support() != previous.support()
                || elapsed >= self.next_trace)
        {
            trace_state(elapsed, self.critter);
            self.next_trace = elapsed + 0.1;
        }
    }
}

fn trace_state(elapsed: f64, critter: Critter) {
    let support = match critter.support() {
        Some(SurfaceId {
            window: Some(id),
            edge,
        }) => format!("{id}:{edge:?}"),
        Some(SurfaceId { window: None, edge }) => format!("screen:{edge:?}"),
        None => "-".to_owned(),
    };
    println!(
        "t={elapsed:.3} state={} feet={:.2},{:.2} support={support}",
        critter.state.name(),
        critter.feet.x,
        critter.feet.y,
    );
}

struct Drag {
    offset: Point,
    samples: VecDeque<(Instant, Point)>,
}

impl Drag {
    fn sample(&mut self, now: Instant, cursor: Point) {
        self.samples.push_back((now, cursor));
        while self
            .samples
            .front()
            .is_some_and(|&(time, _)| now - time > THROW_SAMPLE_TIME)
        {
            self.samples.pop_front();
        }
    }

    fn velocity(&self, now: Instant, cursor: Point) -> Point {
        let Some(&(time, start)) = self.samples.front() else {
            return Point::default();
        };
        let dt = (now - time).as_secs_f64();
        if dt < 0.025 {
            return Point::default();
        }
        let delta = cursor - start;
        Point::new(
            (delta.x / dt).clamp(-850.0, 850.0),
            (delta.y / dt).clamp(-800.0, 800.0),
        )
    }
}

fn render_center(feet: Point) -> Point {
    feet - Point::new(0.0, PET_HEIGHT as f64 * 0.5)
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
    drag: Option<Drag>,
    simulation: Option<Simulation>,
    tracking: Option<WindowTracker>,
    yaw: f32,
    presented_yaw: f32,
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
        let visible_rect = Rect::from_origin_size(
            Point::new(visible.origin.x, main_top - visible.max().y),
            Point::new(visible.size.width, visible.size.height),
        );
        let simulation = matches!(mode, Mode::Pet | Mode::Desktop)
            .then(|| Simulation::new(visible_rect, options));
        let track = Track {
            center: Point::new(visible.mid().x, main_top - visible.mid().y),
            straight: (visible.size.width - WINDOW_SIZE - 160.0).clamp(1.0, 640.0),
            radius: ((visible.size.height - WINDOW_SIZE) / 2.0).clamp(1.0, 76.0),
        };
        let center = if matches!(mode, Mode::Walk(_)) {
            track.position(0.0)
        } else if let Some(simulation) = &simulation {
            render_center(simulation.critter.feet)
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
        let origin = centered_origin(
            if matches!(mode, Mode::Walk(_)) {
                track.center
            } else {
                center
            },
            viewport,
            scale,
        );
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
        let yaw = if simulation.is_some() {
            0.68
        } else {
            PREVIEW_YAW
        };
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
            drag: None,
            simulation,
            tracking: (mode == Mode::Pet || options.probe_windows)
                .then(|| WindowTracker::new(now, options.probe_windows)),
            yaw,
            presented_yaw: yaw,
            mode,
            started: now,
            next_frame: now,
            next_pointer: now,
            hidden: false,
            frames: 0,
            polls: 0,
        })
    }

    fn refresh_rate_motion(&self) -> bool {
        self.drag.is_some()
            || matches!(self.mode, Mode::Walk(_))
            || self
                .simulation
                .as_ref()
                .is_some_and(|sim| sim.critter.state.animated_at_refresh_rate())
    }

    fn uses_display_link(&self) -> bool {
        self.display_link.is_some() && self.refresh_rate_motion()
    }

    fn sync_display_link(&mut self) {
        if let Some(link) = &self.display_link {
            let should_pause = !self.refresh_rate_motion();
            if link.isPaused() != should_pause {
                link.setPaused(should_pause);
                self.next_frame = Instant::now();
            }
        }
    }

    fn report_activity(&self, event: &str) {
        let (polled, attached) = self
            .tracking
            .as_ref()
            .map_or((0, 0), |tracking| (tracking.polls, tracking.fast_polls));
        println!(
            "{event} frames={} pointer_polls={} hidden={} window_polls={polled} fast_polls={attached}",
            self.frames, self.polls, self.hidden
        );
    }

    fn hide(&mut self) {
        self.hidden = true;
        self.drag = None;
        if let Some(link) = self.display_link.take() {
            link.invalidate();
        }
        self.panel.setIgnoresMouseEvents(true);
        self.panel.orderOut(None);
    }

    fn pointer_down(&mut self, location: NSPoint) {
        let cursor = self.desktop_point(location);
        if self.hits(cursor) && self.drag.is_none() {
            let now = Instant::now();
            let mut drag = Drag {
                offset: cursor - self.center,
                samples: VecDeque::new(),
            };
            if let Some(sim) = &mut self.simulation {
                drag.offset = cursor - sim.critter.feet;
                drag.sample(now, cursor);
                sim.advance(
                    (now - self.started).as_secs_f64(),
                    Input::Hold(sim.critter.feet),
                );
            } else {
                self.mode = Mode::Still;
            }
            self.drag = Some(drag);
            self.next_frame = now;
            self.sync_display_link();
        }
    }

    fn pointer_up(&mut self, location: NSPoint) {
        if let Some(mut drag) = self.drag.take() {
            let cursor = self.desktop_point(location);
            let now = Instant::now();
            if let Some(sim) = &mut self.simulation {
                drag.sample(now, cursor);
                sim.advance(
                    (now - self.started).as_secs_f64(),
                    Input::Release {
                        feet: cursor - drag.offset,
                        velocity: drag.velocity(now, cursor),
                    },
                );
            } else {
                self.center = cursor - drag.offset;
            }
            self.next_frame = now;
            self.next_pointer = now;
            self.sync_display_link();
        }
    }

    fn present(&mut self, elapsed: f64) -> Result<(), &'static str> {
        let elapsed = elapsed.max(self.pose_time);
        let cursor = self
            .drag
            .as_ref()
            .map(|_| self.desktop_point(NSEvent::mouseLocation()));
        let action = if let Some(sim) = &mut self.simulation {
            let input = if let (Some(drag), Some(cursor)) = (&mut self.drag, cursor) {
                drag.sample(Instant::now(), cursor);
                Input::Hold(cursor - drag.offset)
            } else {
                Input::Free
            };
            sim.advance(elapsed, input);
            self.center = render_center(sim.critter.feet);
            let target = sim.critter.facing * 0.68;
            let max_turn = (elapsed - self.pose_time).min(0.1) as f32 * 10.0;
            self.yaw += (target - self.yaw).clamp(-max_turn, max_turn);
            let (name, repeat) = sim.critter.state.animation();
            self.pet.action(name, repeat)
        } else if let (Some(drag), Some(cursor)) = (&self.drag, cursor) {
            self.center = cursor - drag.offset;
            self.pet.action("dangle", true)
        } else {
            match self.mode {
                Mode::Walk(speed) => {
                    self.center = self.track.position(elapsed * f64::from(speed));
                    self.pet.action("walk", true)
                }
                Mode::Demo => {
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
            }
        };
        let freeze_after = self.simulation.as_ref().is_some_and(|sim| {
            matches!(sim.critter.state, State::Sit(_))
                && elapsed - sim.state_since >= f64::from(self.pet.rig.clips[action.clip].duration)
        }) || (self.mode == Mode::Still && self.drag.is_none());
        let was_held = if self.drag.is_some() || !freeze_after {
            self.still_pose_time.take()
        } else {
            None
        };
        self.animator
            .select(&self.pet.rig, action, elapsed, was_held);
        self.pose_time = elapsed;
        if self.draw(elapsed, freeze_after)? {
            self.frames += 1;
        }
        self.sync_display_link();
        if let Some(tracking) = &mut self.tracking {
            let attached = self.simulation.as_ref().is_some_and(|sim| {
                sim.critter
                    .support()
                    .is_some_and(|surface| surface.window.is_some())
            });
            tracking.set_attached(Instant::now(), attached);
        }
        Ok(())
    }

    fn tick(&mut self, now: Instant) -> AppResult<()> {
        if let Some(tracking) = &mut self.tracking
            && tracking.poll_if_due(now)
            && self.mode == Mode::Pet
            && let Some(sim) = &mut self.simulation
        {
            sim.world = World::new(sim.screen, &tracking.snapshot);
            self.next_frame = now;
        }
        if !self.uses_display_link() && now >= self.next_frame {
            self.present((now - self.started).as_secs_f64())?;
            let active = self.refresh_rate_motion() || self.animator.is_fading();
            let period = if !active
                && self
                    .simulation
                    .as_ref()
                    .is_some_and(|sim| matches!(sim.critter.state, State::Sit(_)))
            {
                Mode::Still.frame_period(self.refresh_hz, false)
            } else {
                self.mode.frame_period(self.refresh_hz, active)
            };
            self.next_frame = advance(self.next_frame, period, now);
        }
        if now >= self.next_pointer {
            let captures =
                self.drag.is_some() || self.hits(self.desktop_point(NSEvent::mouseLocation()));
            if self.panel.ignoresMouseEvents() == captures {
                self.panel.setIgnoresMouseEvents(!captures);
            }
            self.polls += 1;
            self.next_pointer = advance(self.next_pointer, POINTER_PERIOD, now);
        }
        Ok(())
    }

    fn draw(&mut self, elapsed: f64, can_freeze: bool) -> Result<bool, &'static str> {
        let mut origin = self.panel_origin();
        let local = self.center - origin;
        let mut scale = self.panel.backingScaleFactor();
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
            Viewport {
                pixels: pixels(self.viewport, scale),
                points: self.viewport,
                center: local,
                clip: self
                    .simulation
                    .as_ref()
                    .map(|sim| screen_clip(sim.screen, origin, self.viewport, scale)),
            },
            self.yaw,
            &self.pet,
            palette,
        );
        if matches!(result, Ok(true)) {
            self.presented_pose = *palette;
            self.presented_yaw = self.yaw;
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
        self.pet.hits(
            cursor - self.center,
            self.presented_yaw,
            &self.presented_pose,
        )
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

fn screen_clip(screen: Rect, origin: Point, viewport: Point, scale: f64) -> [u32; 4] {
    let [width, height] = pixels(viewport, scale);
    let pixel = |point: f64, origin: f64, limit: u32| {
        ((point - origin) * scale)
            .round()
            .clamp(0.0, f64::from(limit)) as u32
    };
    let left = pixel(screen.left, origin.x, width);
    let top = pixel(screen.top, origin.y, height);
    let right = pixel(screen.right, origin.x, width);
    let bottom = pixel(screen.bottom, origin.y, height);
    [left, top, right - left, bottom - top]
}
