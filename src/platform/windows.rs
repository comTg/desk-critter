mod desktop;
mod login;

use super::common::{
    AppResult, Drag, LIFECYCLE_PERIOD, Options, POINTER_PERIOD, PREVIEW_YAW, Simulation, USAGE,
    advance, apply_command, centered_origin, demo_action, edge_margin, load_settings, make_track,
    neighbor, pixels, render_center, screen_at, screen_clip, viewport_size,
};
use super::tray::{Command, Tray};
use crate::animation::{Animator, MAX_JOINTS};
use crate::behavior::{Input, State};
use crate::model::{Asset, Pet};
use crate::motion::{Mode, Point, Track};
use crate::render::{Renderer, Viewport};
use crate::settings::{Activity, Settings};
use crate::world::{GROUND, Rect, Window as PlatformWindow};
use desktop::{Display, WindowHooks};
use glam::Mat4;
use std::{
    collections::VecDeque,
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

#[derive(Clone, Copy)]
enum Event {
    Menu(Command),
    WindowsChanged,
    DisplaysChanged,
    Power(bool),
}

pub fn run() -> AppResult<()> {
    let Some(options) = Options::parse()? else {
        println!("{USAGE}");
        return Ok(());
    };
    let path = options.config.clone().map_or_else(login::config_path, Ok)?;
    let settings = load_settings(&path);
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
        error: None,
    };
    event_loop.run_app(&mut application)?;
    application.error.map_or(Ok(()), Err)
}

struct App {
    options: Options,
    path: PathBuf,
    settings: Settings,
    proxy: EventLoopProxy<Event>,
    overlay: Option<Overlay>,
    tray: Option<Tray>,
    error: Option<Box<dyn std::error::Error>>,
}

impl App {
    fn initialize(&self, events: &ActiveEventLoop) -> AppResult<(Overlay, Tray)> {
        let overlay = Overlay::new(events, &self.options, self.settings, self.proxy.clone())?;
        let proxy = self.proxy.clone();
        let tray = Tray::new(self.settings, move |command| {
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
            [
                Some(overlay.next_frame),
                Some(overlay.next_pointer),
                overlay.windows_due,
            ]
        } else {
            if !overlay.hidden && overlay.redraw {
                overlay.redraw = false;
                if let Err(error) = overlay.draw(overlay.pose_time, false) {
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
    pet: Pet,
    animator: Animator,
    pose: [Mat4; MAX_JOINTS],
    pose_time: f64,
    still_pose_time: Option<f64>,
    last_demo_clip: Option<usize>,
    presented: Option<(Point, f32)>,
    track: Track,
    center: Point,
    origin: Point,
    viewport: Point,
    yaw: f32,
    mode: Mode,
    refresh_hz: u32,
    drag: Option<Drag>,
    simulation: Option<Simulation>,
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
        let asset = Asset::load(options.model.as_deref())?;
        let displays = desktop::displays();
        let display_rects: Vec<_> = displays.iter().map(|display| display.work).collect();
        let display = if settings.current_screen_only {
            screen_at(&display_rects, desktop::cursor()).unwrap_or_default()
        } else {
            0
        };
        let monitor = displays.get(display).ok_or("no display available")?;
        let work = virtual_rect(monitor.work, monitor.scale);
        let scale = settings.size.scale();
        let mut simulation = matches!(options.mode, Mode::Pet | Mode::Desktop)
            .then(|| Simulation::new(work, options, &asset.pet));
        if let Some(sim) = &mut simulation {
            sim.update_world(work, &[], scale);
            sim.critter.relocate(&sim.world, sim.critter.feet, true);
        }
        let track = make_track(work);
        let center = if matches!(options.mode, Mode::Walk(_)) {
            track.position(0.0)
        } else if let Some(sim) = &simulation {
            render_center(sim.critter.feet, scale, asset.pet.height_points)
        } else {
            track.center
        };
        let viewport = viewport_size(options.mode, &track, scale, asset.pet.height_points);
        let origin = centered_origin(
            if matches!(options.mode, Mode::Walk(_)) {
                track.center
            } else {
                center
            },
            viewport,
            monitor.scale,
        );
        let [width, height] = pixels(viewport, monitor.scale);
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
            &asset,
            options.trace,
        )?;
        let refresh_hz = window
            .current_monitor()
            .and_then(|screen| screen.refresh_rate_millihertz())
            .map_or(60, |millihertz| (millihertz / 1000).max(1));
        let pet = asset.pet;
        let action = match options.mode {
            Mode::Demo => demo_action(&pet, 0.0),
            Mode::Walk(_) => pet.action("walk", true),
            _ => pet.action("idle", true),
        };
        let mut animator = Animator::new(&pet.rig, action);
        let pose = *animator.sample(&pet.rig, 0.0);
        let yaw = if simulation.is_some() {
            0.68
        } else {
            PREVIEW_YAW
        };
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
            pet,
            animator,
            pose,
            pose_time: 0.0,
            still_pose_time: (options.mode == Mode::Still).then_some(0.0),
            last_demo_clip: None,
            presented: None,
            track,
            center,
            origin,
            viewport,
            yaw,
            mode: options.mode,
            refresh_hz,
            drag: None,
            simulation,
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
            if self.drag.take().is_some()
                && let Some(sim) = &mut self.simulation
            {
                sim.critter.relocate(&sim.world, sim.critter.feet, false);
            }
            self.stopped_at.get_or_insert(now);
            self.capture(false);
        }
    }

    fn set_settings(&mut self, settings: Settings, now: Instant) {
        let resized = self.settings.size != settings.size;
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
        let Some((center, yaw)) = self.presented else {
            return false;
        };
        let delta = virtual_point(cursor, self.scale()) - center;
        let size = self.settings.size.scale();
        self.pet.hits(virtual_point(delta, size), yaw, &self.pose)
    }

    fn pointer_down(&mut self, physical: Point) {
        if self.drag.is_some() {
            return;
        }
        let cursor = virtual_point(physical, self.scale());
        let now = Instant::now();
        let elapsed = self.elapsed(now);
        let mut drag = Drag {
            offset: cursor - self.center,
            samples: VecDeque::new(),
        };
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
    }

    fn pointer_up(&mut self, physical: Point) {
        if let Some(mut drag) = self.drag.take() {
            let cursor = virtual_point(physical, self.scale());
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
        }
    }

    fn update_displays(&mut self) {
        let displays = desktop::displays();
        if displays.is_empty() || displays == self.displays {
            return;
        }
        let scale = self.scale();
        let old_display = self.displays[self.display];
        let reference = physical_point(self.center, scale);
        let feet = self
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
        self.center = virtual_point(reference, self.displays[index].scale);
        self.drag = None;
        self.select_display(index, feet, true);
    }

    fn select_display(&mut self, index: usize, physical_feet: Option<Point>, recover: bool) {
        self.display = index;
        let scale = self.scale();
        let work = virtual_rect(self.displays[index].work, scale);
        self.track = make_track(work);
        let size = self.settings.size.scale();
        self.viewport = viewport_size(self.mode, &self.track, size, self.pet.height_points);
        self.update_world();
        if let Some(sim) = &mut self.simulation {
            if recover
                || physical_feet.is_some()
                || sim.world.bounds.clamp(sim.critter.feet) != sim.critter.feet
            {
                let grounded = sim.critter.support() == Some(GROUND);
                let feet =
                    physical_feet.map_or(sim.critter.feet, |feet| virtual_point(feet, scale));
                sim.critter.relocate(&sim.world, feet, grounded);
            }
            self.center = render_center(sim.critter.feet, size, self.pet.height_points);
            if sim.trace_enabled() {
                println!(
                    "display={index} dpi_scale={scale} visible={work:?} feet_bounds={:?}",
                    sim.world.bounds
                );
            }
        } else {
            let margin = edge_margin(self.pet.height_points, size);
            let dx = margin.x.min((work.right - work.left) * 0.5);
            let dy = margin.y.min((work.bottom - work.top) * 0.5);
            self.center = Rect {
                left: work.left + dx,
                right: work.right - dx,
                top: work.top + dy,
                bottom: work.bottom - dy,
            }
            .clamp(self.center);
        }
        self.reposition(self.center);
        self.presented = None;
        self.redraw = true;
        self.next_frame = Instant::now();
    }

    fn update_world(&mut self) {
        let scale = self.scale();
        let rect = virtual_rect(self.displays[self.display].work, scale);
        if let Some(sim) = &mut self.simulation {
            let windows = if self.mode == Mode::Pet {
                self.window_snapshot
                    .iter()
                    .map(|window| PlatformWindow {
                        id: window.id,
                        rect: virtual_rect(window.rect, scale),
                    })
                    .collect::<Vec<_>>()
            } else {
                Vec::new()
            };
            sim.update_world(rect, &windows, self.settings.size.scale());
        }
    }

    fn cross_displays(&mut self, cursor: Option<Point>) {
        let Some(sim) = &self.simulation else { return };
        if let (Some(drag), Some(cursor)) = (&self.drag, cursor) {
            if let Some(index) = screen_at(&self.display_rects, cursor)
                && index != self.display
            {
                let scale = self.scale();
                let new_scale = self.displays[index].scale;
                let offset = physical_point(drag.offset, scale);
                self.select_display(index, Some(cursor - offset), false);
                if let Some(drag) = &mut self.drag {
                    drag.offset = virtual_point(offset, new_scale);
                    drag.samples.clear();
                }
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
                    &self.display_rects,
                    self.display,
                    direction,
                    (f64::from(self.pet.height_points) + 8.0)
                        * self.settings.size.scale()
                        * self.scale(),
                )
                && cursor.is_none_or(|point| screen_at(&self.display_rects, point) == Some(index))
            {
                let work = self.displays[index].work;
                let feet = Point::new(
                    if direction > 0.0 {
                        work.left
                    } else {
                        work.right
                    },
                    sim.critter.feet.y * self.scale(),
                );
                self.select_display(index, Some(feet), false);
            }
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
            }
        }
        if now >= self.next_frame {
            let moving = self.present(now)?;
            let period = if !moving
                && self
                    .simulation
                    .as_ref()
                    .is_some_and(|sim| matches!(sim.critter.state, State::Sit(_)))
            {
                Mode::Still.frame_period(self.refresh_hz, false)
            } else {
                self.mode.frame_period(self.refresh_hz, moving)
            };
            self.next_frame = advance(self.next_frame, period, now);
        }
        if now >= self.next_pointer {
            let captures = self.drag.is_some() || self.hits(desktop::cursor());
            self.capture(captures);
            self.polls += 1;
            self.next_pointer = advance(self.next_pointer, POINTER_PERIOD, now);
        }
        Ok(())
    }

    fn present(&mut self, now: Instant) -> Result<bool, &'static str> {
        let elapsed = self.elapsed(now);
        let activity = self.settings.activity;
        let size = self.settings.size.scale();
        let physical_cursor =
            (self.drag.is_some() || activity == Activity::Follow).then(desktop::cursor);
        if !self.settings.current_screen_only {
            self.cross_displays(physical_cursor);
        }
        let cursor = physical_cursor.map(|point| virtual_point(point, self.scale()));
        let action = if let Some(sim) = &mut self.simulation {
            let input = if let (Some(drag), Some(cursor)) = (&mut self.drag, cursor) {
                drag.sample(now, cursor);
                Input::Hold(cursor - drag.offset)
            } else {
                Input::Free
            };
            sim.advance(elapsed, input, activity, cursor.unwrap_or_default());
            self.center = render_center(sim.critter.feet, size, self.pet.height_points);
            let target = sim.facing_yaw(&self.pet);
            let turn = (elapsed - self.pose_time).min(0.1) as f32 * 10.0;
            self.yaw += (target - self.yaw).clamp(-turn, turn);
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
                            self.pet.rig.clips[action.clip].name
                        );
                        self.last_demo_clip = Some(action.clip);
                    }
                    action
                }
                _ => self.pet.action("idle", true),
            }
        };
        let freeze = self.simulation.as_ref().is_some_and(|sim| {
            matches!(sim.critter.state, State::Sit(_))
                && elapsed - sim.state_since >= f64::from(self.pet.rig.clips[action.clip].duration)
        }) || (self.mode == Mode::Still && self.drag.is_none());
        let held = if self.drag.is_some() || !freeze {
            self.still_pose_time.take()
        } else {
            None
        };
        self.animator.select(&self.pet.rig, action, elapsed, held);
        self.animator.set_rate(
            self.simulation
                .as_ref()
                .map_or(1.0, |sim| sim.playback_rate(size)),
            elapsed,
        );
        self.pose_time = elapsed;
        self.draw(elapsed, freeze)?;
        Ok(self.drag.is_some()
            || self.animator.is_fading()
            || self
                .simulation
                .as_ref()
                .is_some_and(|sim| sim.critter.state.animated_at_refresh_rate()))
    }

    fn reposition(&mut self, center: Point) {
        let scale = self.scale();
        self.origin = centered_origin(center, self.viewport, scale);
        let [width, height] = pixels(self.viewport, scale);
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
        let local = self.center - self.origin;
        let margin = edge_margin(self.pet.height_points, size);
        let far = self.viewport - margin;
        if local.x < margin.x || local.y < margin.y || local.x > far.x || local.y > far.y {
            self.reposition(self.center);
        }
        if !self.redraw
            && freeze
            && self.still_pose_time.is_some()
            && self
                .presented
                .is_some_and(|(center, _)| center == self.center)
        {
            return Ok(());
        }
        let scale = self.scale();
        let sample_time = self.still_pose_time.unwrap_or(elapsed);
        let pose = self.animator.sample(&self.pet.rig, sample_time);
        if self.renderer.draw(
            Viewport {
                pixels: pixels(self.viewport, scale),
                points: self.viewport,
                center: self.center - self.origin,
                pet_scale: size as f32,
                clip: self
                    .simulation
                    .as_ref()
                    .map(|sim| screen_clip(sim.screen, self.origin, self.viewport, scale)),
            },
            self.yaw,
            &self.pet,
            pose,
        )? {
            self.pose = *pose;
            self.presented = Some((self.center, self.yaw));
            self.frames += 1;
            self.redraw = false;
            if freeze && !self.animator.is_fading() {
                self.still_pose_time = Some(sample_time);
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
