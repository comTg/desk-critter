mod desktop;
mod login;

use super::actor::Actor;
use super::common::{
    AppResult, LIFECYCLE_PERIOD, Options, POINTER_PERIOD, Simulation, USAGE, advance,
    apply_command, centered_origin, load_settings, pixels, record_greeting, screen_at, screen_clip,
};
use super::tray::{Command, Tray};
use super::update::{self, Status, Updater};
use crate::animation::MAX_JOINTS;
use crate::model::Asset;
use crate::motion::{Mode, Point};
use crate::render::{Renderer, Viewport};
use crate::settings::{Activity, Settings};
use crate::world::{Rect, Window as PlatformWindow};
use desktop::{Display, WindowHooks};
use glam::Mat4;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use tray_icon::menu::ContextMenu;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};
use winit::{
    application::ApplicationHandler,
    dpi::{PhysicalPosition, PhysicalSize},
    event::{ElementState, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    platform::windows::{EventLoopBuilderExtWindows, WindowAttributesExtWindows},
    raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawWindowHandle},
    window::{Window, WindowId, WindowLevel},
};

enum Event {
    Menu(Command),
    Update(Status),
    WindowsChanged,
    DisplaysChanged,
    Power(bool),
}

pub fn run() -> AppResult<()> {
    let mut args = std::env::args_os().skip(1).peekable();
    if update::handle_arguments(&mut args)? {
        return Ok(());
    }
    let args: Vec<_> = args.collect();
    let Some(options) = Options::parse_from(args.iter().cloned())? else {
        println!("{USAGE}");
        return Ok(());
    };
    let path = options.config.clone().map_or_else(login::config_path, Ok)?;
    let settings = Settings {
        click_through: options.click_through,
        ..load_settings(&path)
    };
    let mut builder = EventLoop::<Event>::with_user_event();
    // Keep the process's manifest-selected Per-Monitor V2 context.
    builder.with_dpi_aware(false);
    let event_loop = builder.build()?;
    let proxy = event_loop.create_proxy();
    let mut application = App {
        options,
        path,
        settings,
        proxy,
        overlay: None,
        tray: None,
        updates: Updater::default(),
        error: None,
    };
    event_loop.run_app(&mut application)?;
    if let Some(error) = application.error {
        return Err(error);
    }
    drop(application.overlay);
    drop(application.tray);
    application.updates.finish(args)
}

struct App {
    options: Options,
    path: PathBuf,
    settings: Settings,
    proxy: EventLoopProxy<Event>,
    overlay: Option<Overlay>,
    tray: Option<Tray>,
    updates: Updater,
    error: Option<Box<dyn std::error::Error>>,
}

impl App {
    fn initialize(&mut self, events: &ActiveEventLoop) -> AppResult<(Overlay, Tray)> {
        let overlay = Overlay::new(events, &self.options, self.settings, self.proxy.clone())?;
        let proxy = self.proxy.clone();
        self.updates = Updater::new(self.options.duration.is_none(), move |status| {
            let _ = proxy.send_event(Event::Update(status));
        });
        let proxy = self.proxy.clone();
        let tray = Tray::new(self.settings, self.updates.enabled(), move |command| {
            let _ = proxy.send_event(Event::Menu(command));
        })?;
        Ok((overlay, tray))
    }
}

impl ApplicationHandler<Event> for App {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        if self.overlay.is_none() {
            match self.initialize(events) {
                Ok((overlay, tray)) => {
                    self.overlay = Some(overlay);
                    self.tray = Some(tray);
                }
                Err(error) => {
                    self.error = Some(error);
                    events.exit();
                }
            }
        }
    }

    fn user_event(&mut self, events: &ActiveEventLoop, event: Event) {
        let Some(overlay) = &mut self.overlay else {
            return;
        };
        let now = Instant::now();
        match event {
            Event::Update(status) => {
                if let Some(tray) = &self.tray {
                    self.updates.receive(status, tray);
                }
            }
            Event::Menu(Command::Update) => {
                if let Some(tray) = &self.tray
                    && self.updates.click(tray)
                {
                    events.exit();
                }
            }
            Event::Menu(Command::Quit) => {
                overlay.report("quit");
                events.exit();
            }
            Event::Menu(command) => {
                match apply_command(self.settings, command, &self.path, login::set_login) {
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
            Event::WindowsChanged => {
                if overlay.active() && overlay.tracking.is_some() {
                    overlay
                        .windows_due
                        .get_or_insert(now + Duration::from_millis(16));
                }
            }
            Event::DisplaysChanged => overlay.update_displays(),
            Event::Power(asleep) => {
                overlay.asleep = asleep;
                if !asleep {
                    overlay.update_displays();
                }
                overlay.update_visibility(now);
                if self.options.trace {
                    overlay.report(if asleep { "sleep" } else { "wake" });
                }
            }
        }
    }

    fn window_event(&mut self, events: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(overlay) = &mut self.overlay else {
            return;
        };
        match event {
            WindowEvent::CloseRequested => events.exit(),
            WindowEvent::ScaleFactorChanged { .. } => overlay.update_displays(),
            WindowEvent::RedrawRequested if !overlay.hidden => overlay.redraw = true,
            WindowEvent::CursorMoved { position, .. } if overlay.actor.pointer_held() => {
                let cursor = Point::new(position.x, position.y);
                let scale = overlay.scale();
                let origin = physical_point(overlay.origin, scale);
                let screen = cursor + Point::new(origin.x.round(), origin.y.round());
                overlay.actor.pointer_moved(virtual_point(screen, scale));
            }
            WindowEvent::MouseInput { state, button, .. } if overlay.active() => {
                let cursor = desktop::cursor();
                match (button, state) {
                    (MouseButton::Left, ElementState::Pressed) if overlay.hits(cursor) => {
                        overlay.pointer_down(cursor);
                    }
                    (MouseButton::Left, ElementState::Released) => overlay.pointer_up(cursor),
                    (MouseButton::Right, ElementState::Released) if overlay.hits(cursor) => {
                        if let Some(tray) = &self.tray {
                            // SAFETY: the live HWND belongs to the current UI thread.
                            unsafe {
                                tray.menu
                                    .show_context_menu_for_hwnd(overlay.hwnd as isize, None)
                            };
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        let Some(overlay) = &mut self.overlay else {
            return;
        };
        let now = Instant::now();
        let deadline = self.options.duration.map(|time| overlay.started + time);
        if deadline.is_some_and(|time| now >= time) {
            overlay.report("finished");
            events.exit();
            return;
        }
        let hide_at = self
            .options
            .hide_after
            .filter(|_| !overlay.script_hidden)
            .map(|time| overlay.started + time);
        if hide_at.is_some_and(|time| now >= time) {
            overlay.script_hidden = true;
            overlay.update_visibility(now);
            overlay.report("hidden");
        }
        let check_fullscreen = overlay.settings.hide_fullscreen
            && !overlay.settings.hidden
            && !overlay.asleep
            && !overlay.script_hidden;
        if check_fullscreen && now >= overlay.next_lifecycle {
            overlay.update_visibility(now);
        }
        let deadlines = if overlay.active() {
            if let Err(error) = overlay.tick(now) {
                self.error = Some(error);
                events.exit();
                return;
            }
            if let Some(day) = overlay.actor.take_greeting() {
                record_greeting(&mut self.settings, day, &self.path);
                overlay.settings.greeted = self.settings.greeted;
            }
            [
                Some(overlay.next_frame),
                Some(overlay.next_pointer),
                overlay.windows_due,
            ]
        } else {
            if !overlay.hidden && overlay.redraw {
                overlay.redraw = false;
                if let Err(error) = overlay.draw(overlay.actor.pose_time, false) {
                    self.error = Some(error.into());
                    events.exit();
                    return;
                }
            }
            [None; 3]
        };
        let next = [
            deadline,
            hide_at.filter(|_| !overlay.script_hidden),
            check_fullscreen.then_some(overlay.next_lifecycle),
        ]
        .into_iter()
        .chain(deadlines)
        .flatten()
        .min();
        events.set_control_flow(next.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }
}

struct Overlay {
    renderer: Renderer<'static>,
    window: Window,
    hwnd: HWND,
    proxy: Box<EventLoopProxy<Event>>,
    actor: Actor,
    pose: [Mat4; MAX_JOINTS],
    presented: Option<(Point, f32)>,
    origin: Point,
    refresh_hz: u32,
    tracking: Option<WindowHooks>,
    track_windows: bool,
    window_snapshot: Vec<PlatformWindow>,
    display_rects: Vec<Rect>,
    displays: Vec<Display>,
    display: usize,
    settings: Settings,
    trace: bool,
    script_hidden: bool,
    hidden: bool,
    fullscreen: bool,
    asleep: bool,
    captures: bool,
    redraw: bool,
    started: Instant,
    stopped_at: Option<Instant>,
    stopped_time: Duration,
    next_frame: Instant,
    next_pointer: Instant,
    next_lifecycle: Instant,
    windows_due: Option<Instant>,
    frames: u64,
    polls: u64,
    window_polls: u64,
}

impl Overlay {
    fn new(
        events: &ActiveEventLoop,
        options: &Options,
        settings: Settings,
        proxy: EventLoopProxy<Event>,
    ) -> AppResult<Self> {
        let Asset {
            pet,
            vertices,
            indices,
        } = Asset::load(options.model.as_deref())?;
        let displays = desktop::displays();
        let display_rects: Vec<_> = displays.iter().map(|display| display.work).collect();
        let display = if settings.current_screen_only {
            screen_at(&display_rects, desktop::cursor()).unwrap_or_default()
        } else {
            0
        };
        let monitor = displays.get(display).ok_or("no display available")?;
        let work = virtual_rect(monitor.work, monitor.scale);
        let mut actor = Actor::new(pet, options, work, settings.size.scale());
        actor.set_click_through(settings.click_through);
        actor.keep_time(desktop::local_time, settings.greeted);
        let origin = centered_origin(actor.focus(), actor.viewport, monitor.scale);
        let [width, height] = pixels(actor.viewport, monitor.scale);
        let window = events.create_window(
            Window::default_attributes()
                .with_title("Desk Critter")
                .with_inner_size(PhysicalSize::new(width, height))
                .with_position(PhysicalPosition::new(
                    (origin.x * monitor.scale).round() as i32,
                    (origin.y * monitor.scale).round() as i32,
                ))
                .with_resizable(false)
                .with_decorations(false)
                .with_transparent(true)
                .with_active(false)
                .with_window_level(WindowLevel::AlwaysOnTop)
                .with_no_redirection_bitmap(true)
                .with_skip_taskbar(true)
                .with_drag_and_drop(false)
                .with_visible(false),
        )?;
        let RawWindowHandle::Win32(raw) = window.window_handle()?.as_raw() else {
            return Err("expected a Win32 window".into());
        };
        let hwnd = raw.hwnd.get() as HWND;
        // DirectComposition supplies the pixels. A layered window also lets the
        // system route WS_EX_TRANSPARENT clicks to windows on other threads.
        // SAFETY: hwnd belongs to the live, hidden winit window on this thread.
        unsafe {
            let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(
                hwnd,
                GWL_EXSTYLE,
                style
                    | (WS_EX_NOACTIVATE
                        | WS_EX_TOOLWINDOW
                        | WS_EX_TRANSPARENT
                        | WS_EX_LAYERED
                        | WS_EX_NOREDIRECTIONBITMAP) as isize,
            );
            if SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA) == 0 {
                return Err(std::io::Error::last_os_error().into());
            }
        }
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        descriptor.backends = wgpu::Backends::DX12;
        descriptor.backend_options.dx12.presentation_system =
            wgpu::Dx12SwapchainKind::DxgiFromVisual;
        descriptor.backend_options.dx12.shader_compiler = wgpu::Dx12Compiler::Fxc;
        let instance = wgpu::Instance::new(descriptor);
        // SAFETY: the renderer field is destroyed before the winit window field.
        let surface = unsafe {
            instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                raw_display_handle: Some(window.display_handle()?.as_raw()),
                raw_window_handle: RawWindowHandle::Win32(raw),
            })?
        };
        let renderer = Renderer::new(
            &instance,
            surface,
            [width, height],
            wgpu::CompositeAlphaMode::PreMultiplied,
            (&actor.pet, &vertices, &indices),
            options.trace,
        )?;
        let refresh_hz = window
            .current_monitor()
            .and_then(|screen| screen.refresh_rate_millihertz())
            .map_or(60, |millihertz| (millihertz / 1000).max(1));
        let pose = *actor.animator.sample(&actor.pet.rig, 0.0);
        let proxy = Box::new(proxy);
        // SAFETY: the proxy is pinned by its heap allocation until Drop removes this subclass.
        if unsafe {
            SetWindowSubclass(
                hwnd,
                Some(subclass),
                1,
                (&*proxy as *const EventLoopProxy<Event>) as usize,
            )
        } == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        let started = Instant::now();
        let mut overlay = Self {
            renderer,
            window,
            hwnd,
            proxy,
            actor,
            pose,
            presented: None,
            origin,
            refresh_hz,
            tracking: None,
            track_windows: options.mode == Mode::Pet || options.probe_windows,
            window_snapshot: Vec::new(),
            display_rects,
            displays,
            display,
            settings,
            trace: options.trace,
            script_hidden: false,
            hidden: true,
            fullscreen: false,
            asleep: false,
            captures: false,
            redraw: true,
            started,
            stopped_at: None,
            stopped_time: Duration::ZERO,
            next_frame: started,
            next_pointer: started,
            next_lifecycle: started,
            windows_due: None,
            frames: 0,
            polls: 0,
            window_polls: 0,
        };
        overlay.update_visibility(started);
        Ok(overlay)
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

    fn update_visibility(&mut self, now: Instant) {
        self.next_lifecycle = now + LIFECYCLE_PERIOD;
        let fullscreen =
            self.settings.hide_fullscreen && !self.asleep && desktop::fullscreen(&self.displays);
        let hidden = self.settings.hidden || self.script_hidden || self.asleep || fullscreen;
        if hidden != self.hidden {
            self.hidden = hidden;
            // SAFETY: show without activating or hide our own top-level window.
            unsafe { ShowWindow(self.hwnd, if hidden { SW_HIDE } else { SW_SHOWNOACTIVATE }) };
            self.redraw = true;
        }
        if fullscreen != self.fullscreen {
            self.fullscreen = fullscreen;
            if self.trace {
                self.report(if fullscreen {
                    "fullscreen-enter"
                } else {
                    "fullscreen-exit"
                });
            }
        }
        if self.active() {
            if let Some(stopped_at) = self.stopped_at.take() {
                self.stopped_time += now - stopped_at;
                self.next_frame = now;
                self.next_pointer = now;
            }
            if self.track_windows && self.tracking.is_none() {
                match WindowHooks::new((*self.proxy).clone()) {
                    Ok(hooks) => {
                        self.tracking = Some(hooks);
                        self.windows_due = Some(now);
                    }
                    Err(error) => {
                        self.track_windows = false;
                        eprintln!("desk-critter: could not install window notifications: {error}");
                    }
                }
            }
        } else {
            self.tracking = None;
            self.windows_due = None;
            self.actor.forget_windows();
            self.actor.cancel_pointer();
            self.stopped_at.get_or_insert(now);
            self.capture(false);
        }
    }

    fn set_settings(&mut self, settings: Settings, now: Instant) {
        let resized = self.settings.size != settings.size;
        if self.settings.activity != settings.activity {
            self.actor.cancel_prop();
        }
        if self.actor.set_click_through(settings.click_through) {
            // Let the next click through at once rather than at the next pointer poll.
            self.capture(self.actor.pointer_held());
            self.next_pointer = now;
        }
        self.settings = settings;
        if resized {
            self.select_display(self.display, None, false);
        }
        self.next_frame = now;
        self.update_visibility(now);
    }

    fn report(&self, event: &str) {
        println!(
            "{event} frames={} pointer_polls={} hidden={} window_polls={}",
            self.frames, self.polls, self.hidden, self.window_polls
        );
    }

    fn scale(&self) -> f64 {
        self.displays[self.display].scale
    }

    fn capture(&mut self, captures: bool) {
        if captures != self.captures {
            self.captures = captures;
            // SAFETY: only the transparent extended-style bit of our live HWND is changed.
            unsafe {
                let style = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
                let bit = WS_EX_TRANSPARENT as isize;
                SetWindowLongPtrW(
                    self.hwnd,
                    GWL_EXSTYLE,
                    if captures { style & !bit } else { style | bit },
                );
            }
        }
    }

    fn hits(&self, cursor: Point) -> bool {
        let Some((center, yaw)) = self.presented.filter(|_| self.actor.takes_pointer()) else {
            return false;
        };
        let delta = virtual_point(cursor, self.scale()) - center;
        let size = self.settings.size.scale();
        self.actor
            .pet
            .hits(virtual_point(delta, size), yaw, &self.pose)
            && !self
                .renderer
                .door_covers(delta, f64::from(self.actor.pet.height_points) * size)
    }

    /// Whether the cursor lies on the head as last drawn, in click-through mode too.
    fn touches_head(&self, cursor: Point) -> bool {
        let Some((center, yaw)) = self.presented else {
            return false;
        };
        let delta = virtual_point(cursor, self.scale()) - center;
        let size = self.settings.size.scale();
        self.actor
            .pet
            .touches_head(virtual_point(delta, size), yaw, &self.pose)
    }

    fn pointer_down(&mut self, physical: Point) {
        let cursor = virtual_point(physical, self.scale());
        let now = Instant::now();
        if self.actor.pointer_down(now, cursor) {
            self.next_frame = now;
        }
    }

    fn pointer_up(&mut self, physical: Point) {
        let cursor = virtual_point(physical, self.scale());
        let now = Instant::now();
        let elapsed = self.elapsed(now);
        if self
            .actor
            .release(now, elapsed, cursor, self.settings.activity)
        {
            self.next_frame = now;
            self.next_pointer = now;
        }
    }

    fn update_displays(&mut self) {
        let displays = desktop::displays();
        if displays.is_empty() || displays == self.displays {
            return;
        }
        let scale = self.scale();
        let old_display = self.displays[self.display];
        let reference = physical_point(self.actor.center, scale);
        let feet = self
            .actor
            .simulation
            .as_ref()
            .map(|sim| physical_point(sim.critter.feet, scale));
        self.display_rects = displays.iter().map(|display| display.work).collect();
        let same = displays
            .iter()
            .position(|display| display.handle == old_display.handle);
        let index = same
            .or_else(|| screen_at(&self.display_rects, reference))
            .unwrap_or_default();
        self.displays = displays;
        self.actor.center = virtual_point(reference, self.displays[index].scale);
        self.actor.cancel_pointer();
        self.select_display(index, feet, true);
    }

    fn select_display(&mut self, index: usize, physical_feet: Option<Point>, recover: bool) {
        self.display = index;
        let scale = self.scale();
        let work = virtual_rect(self.displays[index].work, scale);
        let windows = self.world_windows();
        let feet = physical_feet.map(|feet| virtual_point(feet, scale));
        self.actor
            .place(work, &windows, self.settings.size.scale(), feet, recover);
        if let Some(sim) = &self.actor.simulation
            && sim.trace_enabled()
        {
            println!(
                "display={index} dpi_scale={scale} visible={work:?} feet_bounds={:?}",
                sim.world.bounds
            );
        }
        self.reposition(self.actor.center);
        self.presented = None;
        self.redraw = true;
        self.next_frame = Instant::now();
    }

    // The tracked windows in the logical units of the current display.
    fn world_windows(&self) -> Vec<PlatformWindow> {
        if self.actor.mode != Mode::Pet {
            return Vec::new();
        }
        let scale = self.scale();
        self.window_snapshot
            .iter()
            .map(|window| PlatformWindow {
                id: window.id,
                rect: virtual_rect(window.rect, scale),
            })
            .collect()
    }

    fn update_world(&mut self) {
        let rect = virtual_rect(self.displays[self.display].work, self.scale());
        let windows = self.world_windows();
        if let Some(sim) = &mut self.actor.simulation {
            sim.update_world(rect, &windows, self.settings.size.scale());
        }
    }

    fn cross_displays(&mut self, cursor: Option<Point>) {
        if self.actor.simulation.is_none() {
            return;
        }
        if let (Some(drag), Some(cursor)) = (&self.actor.drag, cursor) {
            if let Some(index) = screen_at(&self.display_rects, cursor)
                && index != self.display
            {
                let scale = self.scale();
                let new_scale = self.displays[index].scale;
                let offset = physical_point(drag.offset, scale);
                self.select_display(index, Some(cursor - offset), false);
                if let Some(drag) = &mut self.actor.drag {
                    drag.offset = virtual_point(offset, new_scale);
                    drag.samples.clear();
                }
            }
        } else if let Some((index, x)) = self.actor.walk_off(
            &self.display_rects,
            self.display,
            (f64::from(self.actor.pet.height_points) + 8.0)
                * self.settings.size.scale()
                * self.scale(),
            cursor,
            self.settings.activity,
        ) && let Some(sim) = &self.actor.simulation
        {
            let feet = Point::new(x, sim.critter.feet.y * self.scale());
            self.select_display(index, Some(feet), false);
        }
    }

    fn tick(&mut self, now: Instant) -> AppResult<()> {
        if self.windows_due.is_some_and(|due| now >= due) {
            self.windows_due = None;
            if let Some(tracking) = &self.tracking {
                let snapshot = tracking.read();
                self.window_polls += 1;
                if snapshot != self.window_snapshot {
                    self.window_snapshot = snapshot;
                    self.update_world();
                    self.next_frame = now;
                }
                // Every read counts, so the first after resuming sets the baseline.
                if self.actor.mode == Mode::Pet
                    && self
                        .actor
                        .observe_windows(&self.world_windows(), self.settings.activity)
                {
                    self.next_frame = now;
                }
            }
        }
        if now >= self.next_frame {
            let period = self.present(now)?;
            self.next_frame = advance(self.next_frame, period, now);
        }
        if now >= self.next_pointer {
            let physical = desktop::cursor();
            let captures = self.actor.pointer_held() || self.hits(physical);
            self.capture(captures);
            let over_head = self.touches_head(physical);
            if self.actor.observe_pointer(
                self.elapsed(now),
                virtual_point(physical, self.scale()),
                over_head,
                self.settings.activity,
                self.settings.size.scale(),
            ) {
                self.next_frame = now;
            }
            self.polls += 1;
            self.next_pointer = advance(self.next_pointer, POINTER_PERIOD, now);
        }
        Ok(())
    }

    fn present(&mut self, now: Instant) -> Result<Duration, &'static str> {
        let elapsed = self.elapsed(now);
        let activity = self.settings.activity;
        let size = self.settings.size.scale();
        let physical_cursor =
            (self.actor.pointer_held() || activity == Activity::Follow).then(desktop::cursor);
        if !self.settings.current_screen_only {
            self.cross_displays(physical_cursor);
        }
        let cursor = physical_cursor.map(|point| virtual_point(point, self.scale()));
        self.actor.set_prop_view(self.origin);
        let freeze = self.actor.step(now, elapsed, cursor, activity, size);
        self.draw(elapsed, freeze)?;
        Ok(Duration::from_secs(1) / self.actor.frame_rate(self.refresh_hz, freeze))
    }

    fn reposition(&mut self, center: Point) {
        let scale = self.scale();
        self.origin = centered_origin(center, self.actor.viewport, scale);
        let [width, height] = pixels(self.actor.viewport, scale);
        // SAFETY: hwnd and monitor are live and sizes/coordinates are physical pixels.
        unsafe {
            SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                (self.origin.x * scale).round() as i32,
                (self.origin.y * scale).round() as i32,
                width as i32,
                height as i32,
                SWP_NOACTIVATE,
            )
        };
        self.refresh_hz = self
            .window
            .current_monitor()
            .and_then(|screen| screen.refresh_rate_millihertz())
            .map_or(60, |millihertz| (millihertz / 1000).max(1));
    }

    fn draw(&mut self, elapsed: f64, freeze: bool) -> Result<(), &'static str> {
        let size = self.settings.size.scale();
        let local = self.actor.center - self.origin;
        let margin = self.actor.view_margin(size);
        let far = self.actor.viewport - margin;
        if local.x < margin.x || local.y < margin.y || local.x > far.x || local.y > far.y {
            self.reposition(self.actor.center);
        }
        let actor = &mut self.actor;
        if !self.redraw
            && freeze
            && actor.still_pose_time.is_some()
            && self
                .presented
                .is_some_and(|(center, _)| center == actor.center)
        {
            return Ok(());
        }
        let scale = self.displays[self.display].scale;
        let sample_time = actor.still_pose_time.unwrap_or(elapsed);
        let prop_phase = actor.prop_phase();
        let scene_art = actor.scene_art();
        let body_visible = actor.body_visible();
        let pose = actor.animator.sample(&actor.pet.rig, sample_time);
        if self.renderer.draw(
            Viewport {
                pixels: pixels(actor.viewport, scale),
                points: actor.viewport,
                center: actor.center - self.origin,
                pet_scale: size as f32,
                clip: actor
                    .simulation
                    .as_ref()
                    .map(|sim| screen_clip(sim.screen, self.origin, actor.viewport, scale)),
                shadow: actor.simulation.as_ref().map_or(1.0, Simulation::shadow),
                prop_phase,
                scene_art,
                body_visible,
            },
            actor.yaw,
            &actor.pet,
            pose,
        )? {
            self.pose = *pose;
            self.presented = body_visible.then_some((actor.center, actor.yaw));
            self.frames += 1;
            self.redraw = false;
            if freeze && !actor.animator.is_fading() {
                actor.still_pose_time = Some(sample_time);
            }
        }
        Ok(())
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        // SAFETY: remove the subclass while both its window and proxy still live.
        unsafe { RemoveWindowSubclass(self.hwnd, Some(subclass), 1) };
    }
}

unsafe extern "system" fn subclass(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    reference: usize,
) -> LRESULT {
    // SAFETY: Overlay owns the proxy and installed this callback on its UI thread.
    let proxy = unsafe { &*(reference as *const EventLoopProxy<Event>) };
    match message {
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            let _ = proxy.send_event(Event::DisplaysChanged);
        }
        WM_POWERBROADCAST => match wparam as u32 {
            PBT_APMSUSPEND => {
                let _ = proxy.send_event(Event::Power(true));
            }
            PBT_APMRESUMEAUTOMATIC => {
                let _ = proxy.send_event(Event::Power(false));
            }
            _ => {}
        },
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        // SAFETY: hwnd is the live window that received this message.
        WM_NCHITTEST
            if unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) } & WS_EX_TRANSPARENT as isize
                != 0 =>
        {
            return HTTRANSPARENT as LRESULT;
        }
        _ => {}
    }
    // SAFETY: messages outside the cases above stay in winit's normal dispatch chain.
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

fn virtual_point(point: Point, scale: f64) -> Point {
    Point::new(point.x / scale, point.y / scale)
}

fn physical_point(point: Point, scale: f64) -> Point {
    Point::new(point.x * scale, point.y * scale)
}

fn virtual_rect(rect: Rect, scale: f64) -> Rect {
    Rect::from_origin_size(
        virtual_point(Point::new(rect.left, rect.top), scale),
        virtual_point(
            Point::new(rect.right - rect.left, rect.bottom - rect.top),
            scale,
        ),
    )
}
