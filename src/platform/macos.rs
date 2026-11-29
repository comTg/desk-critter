mod lifecycle;
mod windows;

use super::common::{
    AppResult, Drag, LIFECYCLE_PERIOD, Options, POINTER_PERIOD, PREVIEW_YAW, Simulation, USAGE,
    advance, apply_command, centered_origin, demo_action, edge_margin, load_settings, make_track,
    neighbor, pixels, render_center, screen_at, screen_clip, viewport_size,
};
use super::tray::{Command, Tray};
use crate::animation::{Animator, MAX_JOINTS};
use crate::behavior::Input;
use crate::model::{Asset, Pet};
use crate::motion::{HELD_RATE, Mode, Point, Track};
use crate::render::{Renderer, Viewport};
use crate::settings::{Activity, Settings};
use crate::world::{GROUND, Rect, Window};
use glam::Mat4;
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained, sel,
};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSEvent, NSPanel, NSScreen, NSStatusWindowLevel, NSView,
    NSWindowAnimationBehavior, NSWindowCollectionBehavior, NSWindowOcclusionState,
    NSWindowStyleMask,
};
use objc2_foundation::{
    NSNotification, NSPoint, NSRect, NSRunLoop, NSRunLoopCommonModes, NSSize, ns_string,
};
use objc2_quartz_core::{
    CACurrentMediaTime, CADisplayLink, CAFrameRateRange, CAMetalLayer, CATransaction,
};
use std::{
    cell::RefCell,
    collections::VecDeque,
    error::Error,
    path::PathBuf,
    rc::{Rc, Weak},
    time::{Duration, Instant},
};
use tray_icon::menu::ContextMenu;
use windows::WindowPoller;
use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS},
    window::WindowId,
};

type SharedOverlay = RefCell<Option<Overlay>>;

const SLOW_DRAW: Duration = Duration::from_millis(40);

pub fn run() -> AppResult<()> {
    let Some(options) = Options::parse()? else {
        println!("{USAGE}");
        return Ok(());
    };
    let settings_path = match &options.config {
        Some(path) => path.clone(),
        None => lifecycle::config_path()?,
    };
    let settings = load_settings(&settings_path);
    let event_loop = EventLoop::<OverlayEvent>::with_user_event()
        .with_activation_policy(ActivationPolicy::Accessory)
        .with_activate_ignoring_other_apps(false)
        .with_default_menu(false)
        .build()?;
    let mut app = App {
        options,
        settings_path,
        settings,
        tray: None,
        proxy: event_loop.create_proxy(),
        overlay: Rc::new(SharedOverlay::default()),
        error: None,
    };
    event_loop.run_app(&mut app)?;
    app.error.map_or(Ok(()), Err)
}

enum OverlayEvent {
    Down(NSPoint),
    Up(NSPoint),
    Context(NSPoint),
    Menu(Command),
    Power(bool),
    Displays,
    SpaceChanged,
    Windows(Vec<Window>),
    FrontWindow(Option<Rect>),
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
            let elapsed = overlay.elapsed(Instant::now()) + (link.targetTimestamp() - CACurrentMediaTime()).max(0.0);
            if let Err(error) = overlay.present(elapsed) {
                link.setPaused(true);
                let _ = self.ivars().events.send_event(OverlayEvent::RenderFailed(error));
            }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &NSEvent) {
            self.send(event, OverlayEvent::Down);
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, event: &NSEvent) {
            self.send(event, OverlayEvent::Context);
        }

        #[unsafe(method(critterSleep:))]
        fn critter_sleep(&self, _: &NSNotification) {
            lifecycle::power_event(self, true);
        }

        #[unsafe(method(critterWake:))]
        fn critter_wake(&self, _: &NSNotification) {
            lifecycle::power_event(self, false);
        }

        #[unsafe(method(critterSpace:))]
        fn critter_space(&self, _: &NSNotification) {
            let _ = self.ivars().events.send_event(OverlayEvent::SpaceChanged);
        }

        #[unsafe(method(critterDisplays:))]
        fn critter_displays(&self, _: &NSNotification) {
            let _ = self.ivars().events.send_event(OverlayEvent::Displays);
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
    settings_path: PathBuf,
    settings: Settings,
    tray: Option<Tray>,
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
            let initialized =
                Overlay::new(&self.options, view_state, self.settings).and_then(|overlay| {
                    let proxy = self.proxy.clone();
                    let tray = Tray::new(self.settings, move |command| {
                        let _ = proxy.send_event(OverlayEvent::Menu(command));
                    })?;
                    Ok((overlay, tray))
                });
            match initialized {
                Ok((overlay, tray)) => {
                    self.tray = Some(tray);
                    *self.overlay.borrow_mut() = Some(overlay);
                }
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
        if matches!(event, OverlayEvent::Menu(Command::Quit)) {
            if let Some(overlay) = self.overlay.borrow().as_ref() {
                overlay.report_activity("quit");
            }
            event_loop.exit();
            return;
        }
        let now = Instant::now();
        let mut shared = self.overlay.borrow_mut();
        let Some(overlay) = shared.as_mut() else {
            return;
        };
        match event {
            OverlayEvent::Menu(command) => {
                match apply_command(
                    self.settings,
                    command,
                    &self.settings_path,
                    lifecycle::set_login,
                ) {
                    Ok(settings) => {
                        self.settings = settings;
                        overlay.set_settings(settings, now);
                        if self.options.trace {
                            println!("settings={settings:?}");
                        }
                    }
                    Err(error) => eprintln!("desk-critter: setting could not be saved: {error}"),
                }
                if let Some(tray) = &self.tray {
                    tray.update(self.settings);
                }
            }
            OverlayEvent::Power(sleeping) => {
                overlay.asleep = sleeping;
                if !sleeping {
                    overlay.update_displays();
                    overlay.probe_fullscreen_at = Some(now);
                }
                overlay.update_visibility(now);
                if self.options.trace {
                    overlay.report_activity(if sleeping { "sleep" } else { "wake" });
                }
            }
            OverlayEvent::Displays => {
                overlay.update_displays();
                overlay.probe_fullscreen_at = Some(now);
            }
            OverlayEvent::SpaceChanged => {
                // WindowServer bounds settle after the Space activation notification.
                overlay.probe_fullscreen_at = Some(now + Duration::from_millis(250));
            }
            OverlayEvent::Windows(windows) => overlay.set_windows(windows, now),
            OverlayEvent::FrontWindow(rect) => {
                let mtm = MainThreadMarker::new().expect("AppKit main thread");
                overlay.geometry_fullscreen = overlay.fullscreen_checks()
                    && rect.is_some_and(|rect| lifecycle::covers_display(mtm, rect));
                overlay.update_visibility(now);
            }
            OverlayEvent::Down(location) if overlay.active() => overlay.pointer_down(location),
            OverlayEvent::Up(location) if overlay.active() => overlay.pointer_up(location),
            OverlayEvent::Context(location)
                if overlay.active() && overlay.hits(overlay.desktop_point(location)) =>
            {
                let point = overlay.panel.convertPointFromScreen(location);
                let view = overlay.view.clone();
                let menu = self.tray.as_ref().map(|tray| tray.menu.clone());
                drop(shared);
                if let Some(menu) = menu {
                    let position = tray_icon::menu::dpi::LogicalPosition::new(
                        point.x,
                        view.frame().size.height - point.y,
                    );
                    // SAFETY: the retained NSView belongs to the overlay and is used on the main thread.
                    unsafe {
                        menu.show_context_menu_for_nsview(
                            Retained::as_ptr(&view).cast(),
                            Some(position.into()),
                        )
                    };
                }
            }
            _ => {}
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
        if !overlay.script_hidden && self.options.hide_after.is_some_and(|time| elapsed >= time) {
            overlay.script_hidden = true;
            overlay.update_visibility(now);
            overlay.report_activity("hidden");
        }
        if overlay.fullscreen_checks() {
            let probe_due = overlay
                .probe_fullscreen_at
                .is_some_and(|deadline| now >= deadline);
            if probe_due {
                overlay.request_fullscreen_geometry();
            }
            if probe_due || now >= overlay.next_lifecycle {
                overlay.update_visibility(now);
            }
        }
        let mut deadline = [
            self.options.duration.map(|time| overlay.started + time),
            self.options
                .hide_after
                .filter(|_| !overlay.script_hidden)
                .map(|time| overlay.started + time),
            overlay
                .fullscreen_checks()
                .then_some(overlay.next_lifecycle),
            overlay
                .probe_fullscreen_at
                .filter(|_| overlay.fullscreen_checks()),
        ]
        .into_iter()
        .flatten()
        .min();
        if overlay.active() {
            if let Err(error) = overlay.tick(now) {
                self.error = Some(error);
                event_loop.exit();
                return;
            }
            deadline = [
                deadline,
                (!overlay.uses_display_link()).then_some(overlay.next_frame),
                Some(overlay.next_pointer),
            ]
            .into_iter()
            .flatten()
            .min();
        } else if !overlay.hidden && overlay.redraw_paused {
            match overlay.draw(overlay.pose_time, false) {
                Ok(drawn) => {
                    overlay.redraw_paused = false;
                    overlay.frames += u64::from(drawn);
                }
                Err(error) => {
                    self.error = Some(error.into());
                    event_loop.exit();
                    return;
                }
            }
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
    view: Retained<PointerView>,
    settings: Settings,
    screens: Vec<Rect>,
    screen: usize,
    next_lifecycle: Instant,
    probe_fullscreen_at: Option<Instant>,
    geometry_fullscreen: bool,
    stopped_at: Option<Instant>,
    stopped_time: Duration,
    redraw_paused: bool,
    script_hidden: bool,
    asleep: bool,
    fullscreen: bool,
    main_top: f64,
    refresh_hz: u32,
    link_rate: u32,
    held: bool,
    track: Track,
    center: Point,
    viewport: Point,
    last_still_frame: Option<(Point, f64)>,
    drag: Option<Drag>,
    simulation: Option<Simulation>,
    poller: WindowPoller,
    window_snapshot: Vec<Window>,
    yaw: f32,
    presented_yaw: f32,
    mode: Mode,
    started: Instant,
    next_frame: Instant,
    next_pointer: Instant,
    hidden: bool,
    frames: u64,
    polls: u64,
    trace: bool,
    last_present: Option<Instant>,
    frame_budget: Duration,
    frame_gaps: u64,
}

impl Overlay {
    fn new(options: &Options, view_state: ViewState, settings: Settings) -> AppResult<Self> {
        let mode = options.mode;
        let asset = Asset::load(options.model.as_deref())?;
        let mtm = MainThreadMarker::new().ok_or("AppKit requires the main thread")?;
        let screen = NSScreen::screens(mtm)
            .firstObject()
            .ok_or("no display available")?;
        let (main_top, screens) = lifecycle::displays(mtm).ok_or("no display available")?;
        let mouse = NSEvent::mouseLocation();
        let cursor = Point::new(mouse.x, main_top - mouse.y);
        let active_screen = if settings.current_screen_only {
            screen_at(&screens, cursor).unwrap_or_default()
        } else {
            0
        };
        let visible_rect = screens[active_screen];
        let mut simulation = matches!(mode, Mode::Pet | Mode::Desktop)
            .then(|| Simulation::new(visible_rect, options, &asset.pet));
        let size = settings.size.scale();
        if let Some(sim) = &mut simulation {
            sim.update_world(visible_rect, &[], size);
            sim.critter.relocate(&sim.world, sim.critter.feet, true);
        }
        let track = make_track(visible_rect);
        let center = if matches!(mode, Mode::Walk(_)) {
            track.position(0.0)
        } else if let Some(sim) = &simulation {
            render_center(sim.critter.feet, size, asset.pet.height_points)
        } else {
            track.center
        };
        let viewport = viewport_size(mode, &track, size, asset.pet.height_points);
        let scale = NSScreen::screens(mtm)
            .objectAtIndex(active_screen)
            .backingScaleFactor();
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
        // A reposition commits the panel move and its frame in one transaction.
        // Switching this per frame left the queued direct present stuck for ~1 s.
        layer.setPresentsWithTransaction(true);
        let poller = WindowPoller::spawn(
            view_state.events.clone(),
            mode == Mode::Pet || options.probe_windows,
            options.probe_windows,
            options.trace,
        )?;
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
            options.trace,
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
        let refresh_hz = screen.maximumFramesPerSecond().max(1) as u32;
        let display_link = if objc2::available!(macos = 14.0) {
            // SAFETY: this selector is declared above on PointerView and accepts a CADisplayLink.
            let link = unsafe { panel.displayLinkWithTarget_selector(&view, sel!(displayFrame:)) };
            link.setPaused(true);
            // SAFETY: attach the link to the main run loop with the AppKit common modes constant.
            unsafe { link.addToRunLoop_forMode(&NSRunLoop::mainRunLoop(), NSRunLoopCommonModes) };
            Some(link)
        } else {
            None
        };
        let now = Instant::now();
        lifecycle::observe(&view);
        let mut overlay = Self {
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
            view,
            settings,
            screens,
            screen: active_screen,
            next_lifecycle: now,
            probe_fullscreen_at: Some(now),
            geometry_fullscreen: false,
            stopped_at: None,
            stopped_time: Duration::ZERO,
            redraw_paused: true,
            script_hidden: false,
            asleep: false,
            fullscreen: false,
            main_top,
            refresh_hz,
            link_rate: 0,
            held: mode == Mode::Still,
            track,
            center,
            viewport,
            last_still_frame: None,
            drag: None,
            simulation,
            poller,
            window_snapshot: Vec::new(),
            yaw,
            presented_yaw: yaw,
            mode,
            started: now,
            next_frame: now,
            next_pointer: now,
            hidden: true,
            frames: 0,
            polls: 0,
            trace: options.trace,
            last_present: None,
            frame_budget: Duration::ZERO,
            frame_gaps: 0,
        };
        overlay.read_fullscreen_geometry();
        overlay.update_visibility(now);
        Ok(overlay)
    }

    fn refresh_rate_motion(&self) -> bool {
        self.drag.is_some()
            || matches!(self.mode, Mode::Walk(_))
            || self
                .simulation
                .as_ref()
                .is_some_and(|sim| sim.critter.state.animated_at_refresh_rate())
    }

    fn frame_rate(&self) -> u32 {
        let moving = self.refresh_rate_motion() || self.animator.is_fading();
        self.mode.frame_rate(self.refresh_hz, moving, self.held)
    }

    // The held tier steps behavior on a timer because nothing is presented.
    fn uses_display_link(&self) -> bool {
        self.active() && self.display_link.is_some() && self.frame_rate() > HELD_RATE
    }

    fn sync_display_link(&mut self) {
        let rate = self.uses_display_link().then(|| self.frame_rate());
        if let Some(link) = &self.display_link {
            if let Some(rate) = rate
                && rate != self.link_rate
            {
                set_link_rate(link, rate);
                self.link_rate = rate;
            }
            if link.isPaused() != rate.is_none() {
                link.setPaused(rate.is_none());
                self.next_frame = Instant::now();
            }
        }
    }

    fn report_activity(&self, event: &str) {
        let (polled, attached) = self.poller.counts();
        println!(
            "{event} frames={} pointer_polls={} hidden={} window_polls={polled} fast_polls={attached} frame_gaps={}",
            self.frames, self.polls, self.hidden, self.frame_gaps
        );
    }

    fn active(&self) -> bool {
        !self.hidden && !self.settings.paused
    }

    fn elapsed(&self, now: Instant) -> f64 {
        (self
            .stopped_at
            .unwrap_or(now)
            .saturating_duration_since(self.started)
            - self.stopped_time)
            .as_secs_f64()
    }

    fn fullscreen_checks(&self) -> bool {
        self.settings.hide_fullscreen
            && !self.settings.hidden
            && !self.script_hidden
            && !self.asleep
    }

    // Blocks on WindowServer, so only at startup and from the menu.
    fn read_fullscreen_geometry(&mut self) {
        self.probe_fullscreen_at = None;
        self.geometry_fullscreen = self.fullscreen_checks()
            && lifecycle::fullscreen_geometry(MainThreadMarker::new().expect("AppKit main thread"));
    }

    // The poller answers with OverlayEvent::FrontWindow.
    fn request_fullscreen_geometry(&mut self) {
        self.probe_fullscreen_at = None;
        match self
            .fullscreen_checks()
            .then(lifecycle::frontmost_pid)
            .flatten()
        {
            Some(pid) => self.poller.front_window(pid),
            None => self.geometry_fullscreen = false,
        }
    }

    fn set_windows(&mut self, windows: Vec<Window>, now: Instant) {
        self.window_snapshot = windows;
        if self.mode == Mode::Pet
            && let Some(sim) = &mut self.simulation
        {
            sim.update_world(
                sim.screen,
                &self.window_snapshot,
                self.settings.size.scale(),
            );
            self.next_frame = now;
        }
    }

    fn update_visibility(&mut self, now: Instant) {
        self.next_lifecycle = now + LIFECYCLE_PERIOD;
        let fullscreen = self.fullscreen_checks()
            && (self.geometry_fullscreen
                || lifecycle::fullscreen(MainThreadMarker::new().expect("AppKit main thread")));
        let hidden = self.settings.hidden || self.script_hidden || self.asleep || fullscreen;
        if hidden != self.hidden {
            self.hidden = hidden;
            if hidden {
                self.panel.orderOut(None);
            } else {
                self.panel.orderFrontRegardless();
                self.last_still_frame = None;
                self.redraw_paused = true;
            }
        }
        if self.active() {
            if let Some(stopped_at) = self.stopped_at.take() {
                self.stopped_time += now - stopped_at;
                self.next_frame = now;
                self.next_pointer = now;
            }
        } else {
            if self.drag.take().is_some()
                && let Some(sim) = &mut self.simulation
            {
                sim.critter.relocate(&sim.world, sim.critter.feet, false);
            }
            if self.stopped_at.is_none() {
                self.stopped_at = Some(now);
                self.last_present = None;
                self.panel.setIgnoresMouseEvents(true);
            }
        }
        self.poller.set_running(self.active());
        self.sync_display_link();
        if fullscreen != self.fullscreen {
            self.fullscreen = fullscreen;
            if self
                .simulation
                .as_ref()
                .is_some_and(Simulation::trace_enabled)
            {
                self.report_activity(if fullscreen {
                    "fullscreen-enter"
                } else {
                    "fullscreen-exit"
                });
            }
        }
    }

    fn set_settings(&mut self, settings: Settings, now: Instant) {
        let old_size = self.settings.size.scale();
        let new_visibility = self.settings.hide_fullscreen != settings.hide_fullscreen
            || self.settings.hidden != settings.hidden;
        self.settings = settings;
        if new_visibility {
            self.read_fullscreen_geometry();
        }
        let size = settings.size.scale();
        if size != old_size {
            self.select_screen(self.screen, None, false);
            self.reposition(self.panel.backingScaleFactor());
            self.last_still_frame = None;
            self.redraw_paused = true;
        }
        self.next_frame = now;
        self.update_visibility(now);
    }

    fn update_displays(&mut self) {
        let Some((top, screens)) =
            lifecycle::displays(MainThreadMarker::new().expect("AppKit main thread"))
        else {
            return;
        };
        if self.main_top == top && self.screens == screens {
            self.last_still_frame = None;
            self.redraw_paused = true;
            self.next_frame = Instant::now();
            return;
        }
        // Rebase the old desktop point using the panel's actual AppKit origin.
        let reference = self.center + Point::new(0.0, top - self.main_top);
        let old_screen = self.screens[self.screen];
        let same = screens.iter().position(|screen| *screen == old_screen);
        let index = same
            .or_else(|| screen_at(&screens, reference))
            .unwrap_or_default();
        self.screens = screens;
        self.main_top = top;
        let feet = self
            .simulation
            .as_ref()
            .map(|sim| sim.critter.feet + Point::new(0.0, reference.y - self.center.y));
        self.drag = None;
        self.center = reference;
        self.select_screen(index, feet, same.is_none());
        self.last_still_frame = None;
        self.redraw_paused = true;
        self.next_frame = Instant::now();
    }

    fn select_screen(&mut self, index: usize, feet: Option<Point>, recover: bool) {
        self.screen = index;
        let rect = self.screens[index];
        let size = self.settings.size.scale();
        self.track = make_track(rect);
        self.viewport = viewport_size(self.mode, &self.track, size, self.pet.height_points);
        if let Some(sim) = &mut self.simulation {
            let grounded = sim.critter.support() == Some(GROUND);
            let windows = if self.mode == Mode::Pet {
                self.window_snapshot.as_slice()
            } else {
                &[]
            };
            sim.update_world(rect, windows, size);
            if recover
                || feet.is_some()
                || sim.world.bounds.clamp(sim.critter.feet) != sim.critter.feet
            {
                sim.critter
                    .relocate(&sim.world, feet.unwrap_or(sim.critter.feet), grounded);
            }
            self.center = render_center(sim.critter.feet, size, self.pet.height_points);
            if sim.trace_enabled() {
                println!(
                    "display={index} visible={rect:?} feet_bounds={:?}",
                    sim.world.bounds
                );
            }
        } else {
            let margin = edge_margin(self.pet.height_points, size);
            let dx = margin.x.min((rect.right - rect.left) * 0.5);
            let dy = margin.y.min((rect.bottom - rect.top) * 0.5);
            self.center = Rect {
                left: rect.left + dx,
                right: rect.right - dx,
                top: rect.top + dy,
                bottom: rect.bottom - dy,
            }
            .clamp(self.center);
        }
    }

    fn pointer_down(&mut self, location: NSPoint) {
        let cursor = self.desktop_point(location);
        if self.hits(cursor) && self.drag.is_none() {
            let now = Instant::now();
            let mut drag = Drag {
                offset: cursor - self.center,
                samples: VecDeque::new(),
            };
            let elapsed = self.elapsed(now);
            if let Some(sim) = &mut self.simulation {
                drag.offset = cursor - sim.critter.feet;
                drag.sample(now, cursor);
                sim.advance(
                    elapsed,
                    Input::Hold(sim.critter.feet),
                    self.settings.activity,
                    cursor,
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
            let elapsed = self.elapsed(now);
            if let Some(sim) = &mut self.simulation {
                drag.sample(now, cursor);
                sim.advance(
                    elapsed,
                    Input::Release {
                        feet: cursor - drag.offset,
                        velocity: drag.velocity(now, cursor),
                    },
                    self.settings.activity,
                    cursor,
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
        let now = Instant::now();
        if let Some(gap) = self.last_present.map(|last| now - last)
            && gap > self.frame_budget * 3 / 2
        {
            self.frame_gaps += 1;
            if self.trace {
                println!(
                    "frame_gap t={elapsed:.3} gap_ms={:.1} budget_ms={:.1}",
                    gap.as_secs_f64() * 1000.0,
                    self.frame_budget.as_secs_f64() * 1000.0
                );
            }
        }
        self.last_present = Some(now);
        let elapsed = elapsed.max(self.pose_time);
        let activity = self.settings.activity;
        let size = self.settings.size.scale();
        let cursor = (self.drag.is_some() || activity == Activity::Follow)
            .then(|| self.desktop_point(NSEvent::mouseLocation()));
        if !self.settings.current_screen_only && self.simulation.is_some() {
            self.cross_displays(cursor);
        }
        let action = if let Some(sim) = &mut self.simulation {
            let input = if let (Some(drag), Some(cursor)) = (&mut self.drag, cursor) {
                drag.sample(Instant::now(), cursor);
                Input::Hold(cursor - drag.offset)
            } else {
                Input::Free
            };
            sim.advance(elapsed, input, activity, cursor.unwrap_or_default());
            self.center = render_center(sim.critter.feet, size, self.pet.height_points);
            let target = sim.facing_yaw(&self.pet);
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
            sim.holds_pose(elapsed, f64::from(self.pet.rig.clips[action.clip].duration))
        }) || (self.mode == Mode::Still && self.drag.is_none());
        let was_held = if self.drag.is_some() || !freeze_after {
            self.still_pose_time.take()
        } else {
            None
        };
        self.animator
            .select(&self.pet.rig, action, elapsed, was_held);
        self.animator.set_rate(
            self.simulation
                .as_ref()
                .map_or(1.0, |sim| sim.playback_rate(size)),
            elapsed,
        );
        self.pose_time = elapsed;
        if self.draw(elapsed, freeze_after)? {
            self.frames += 1;
        }
        self.held = freeze_after;
        self.frame_budget = Duration::from_secs(1) / self.frame_rate();
        self.sync_display_link();
        let attached = self.simulation.as_ref().is_some_and(|sim| {
            sim.critter
                .support()
                .is_some_and(|surface| surface.window.is_some())
        });
        self.poller.set_attached(attached);
        Ok(())
    }

    fn tick(&mut self, now: Instant) -> AppResult<()> {
        if !self.uses_display_link() && now >= self.next_frame {
            self.present(self.elapsed(now))?;
            self.next_frame = advance(self.next_frame, self.frame_budget, now);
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
        let started = Instant::now();
        let size = self.settings.size.scale();
        let margin = edge_margin(self.pet.height_points, size);
        let far_edge = self.viewport - margin;
        let reposition = local.x < margin.x
            || local.x > far_edge.x
            || local.y < margin.y
            || local.y > far_edge.y;
        if reposition {
            if self.trace {
                println!("reposition t={elapsed:.3}");
            }
            // Present for the new origin, then move the panel in the same commit.
            CATransaction::begin();
            CATransaction::setDisableActions(true);
            scale = self.scale_at(self.center).unwrap_or(scale);
            origin = centered_origin(self.center, self.viewport, scale);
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
                pet_scale: size as f32,
                clip: self
                    .simulation
                    .as_ref()
                    .map(|sim| screen_clip(sim.screen, origin, self.viewport, scale)),
                shadow: self.simulation.as_ref().map_or(1.0, Simulation::shadow),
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
        // If the scale guess missed, the panel's real scale differs next frame and forces a redraw.
        self.last_still_frame = (self.still_pose_time.is_some() && matches!(result, Ok(true)))
            .then_some((local, scale));
        if reposition {
            self.reposition(scale);
            CATransaction::commit();
            if let Some(screen) = self.panel.screen() {
                // The next display link sync applies the new tier rate.
                self.refresh_hz = screen.maximumFramesPerSecond().max(1) as u32;
            }
        }
        let spent = started.elapsed();
        if self.trace && spent > SLOW_DRAW {
            println!(
                "slow_draw t={elapsed:.3} ms={:.1} reposition={reposition} drawn={result:?}",
                spent.as_secs_f64() * 1000.0
            );
        }
        result
    }

    // AppKit assigns the panel to the display holding most of it, which holds its center here.
    fn scale_at(&self, center: Point) -> Option<f64> {
        let point = NSPoint::new(center.x, self.main_top - center.y);
        NSScreen::screens(MainThreadMarker::new().expect("AppKit main thread"))
            .iter()
            .find(|screen| {
                let frame = screen.frame();
                (frame.min().x..frame.max().x).contains(&point.x)
                    && (frame.min().y..frame.max().y).contains(&point.y)
            })
            .map(|screen| screen.backingScaleFactor())
    }

    fn hits(&self, cursor: Point) -> bool {
        let delta = cursor - self.center;
        let size = self.settings.size.scale();
        self.pet.hits(
            Point::new(delta.x / size, delta.y / size),
            self.presented_yaw,
            &self.presented_pose,
        )
    }

    fn reposition(&self, scale: f64) {
        let desired = centered_origin(self.center, self.viewport, scale);
        self.panel.setFrame_display(
            NSRect::new(
                NSPoint::new(desired.x, self.main_top - desired.y - self.viewport.y),
                NSSize::new(self.viewport.x, self.viewport.y),
            ),
            false,
        );
    }

    fn cross_displays(&mut self, cursor: Option<Point>) {
        let Some(sim) = &self.simulation else { return };
        if let (Some(drag), Some(cursor)) = (&self.drag, cursor) {
            let feet = cursor - drag.offset;
            if let Some(index) = screen_at(&self.screens, cursor)
                && index != self.screen
            {
                self.select_screen(index, Some(feet), false);
            }
        } else if sim.critter.support() == Some(GROUND) && self.settings.activity != Activity::Stay
        {
            let direction = f64::from(sim.critter.facing);
            let edge = if direction > 0.0 {
                sim.world.bounds.right
            } else {
                sim.world.bounds.left
            };
            if (sim.critter.feet.x - edge).abs() < 0.01
                && let Some(index) = neighbor(
                    &self.screens,
                    self.screen,
                    direction,
                    (f64::from(self.pet.height_points) + 8.0) * self.settings.size.scale(),
                )
                && cursor.is_none_or(|point| screen_at(&self.screens, point) == Some(index))
            {
                let next = self.screens[index];
                let feet = Point::new(
                    if direction > 0.0 {
                        next.left
                    } else {
                        next.right
                    },
                    sim.critter.feet.y,
                );
                self.select_screen(index, Some(feet), false);
            }
        }
    }

    fn panel_origin(&self) -> Point {
        let frame = self.panel.frame();
        Point::new(frame.origin.x, self.main_top - frame.max().y)
    }

    fn desktop_point(&self, point: NSPoint) -> Point {
        Point::new(point.x, self.main_top - point.y)
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        lifecycle::unobserve(&self.view);
        if let Some(link) = self.display_link.take() {
            link.invalidate();
        }
    }
}

fn set_link_rate(link: &CADisplayLink, rate: u32) {
    let hz = rate as f32;
    link.setPreferredFrameRateRange(CAFrameRateRange {
        minimum: hz,
        maximum: hz,
        preferred: hz,
    });
}
