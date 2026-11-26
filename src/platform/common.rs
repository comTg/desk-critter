use crate::animation::Action;
use crate::behavior::{self, Critter, Input, State};
use crate::model::Pet;
use crate::motion::{Mode, Point, Track, WINDOW_SIZE};
use crate::settings::Activity;
use crate::settings::Settings;
use crate::world::{Rect, SurfaceId, Window, World};
use std::{
    collections::VecDeque,
    error::Error,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub type AppResult<T> = Result<T, Box<dyn Error>>;
pub const USAGE: &str = "Usage: desk-critter [--mode pet|desktop|60|200|800|idle|still|demo] [--seed INTEGER] [--trace] [--probe-windows] [--model PATH.glb] [--config PATH.toml] [--hide-after SECONDS] [--duration SECONDS]";
pub const POINTER_PERIOD: Duration = Duration::from_nanos(1_000_000_000 / 30);
pub const LIFECYCLE_PERIOD: Duration = Duration::from_millis(250);
pub const PREVIEW_YAW: f32 = 0.25;
const DEMO_CLIP_SECONDS: f64 = 2.0;
const THROW_SAMPLE_TIME: Duration = Duration::from_millis(115);

pub fn load_settings(path: &Path) -> Settings {
    Settings::load(path).unwrap_or_else(|error| {
        eprintln!("desk-critter: could not read {}: {error}", path.display());
        Settings::default()
    })
}

pub fn apply_command(
    current: Settings,
    command: super::tray::Command,
    path: &Path,
    login: impl Fn(bool) -> AppResult<()>,
) -> AppResult<Settings> {
    let mut next = current;
    command.update(&mut next);
    if next.start_at_login != current.start_at_login {
        login(next.start_at_login)?;
        if let Err(error) = next.save(path) {
            if let Err(rollback_error) = login(current.start_at_login) {
                eprintln!("desk-critter: could not restore start at login: {rollback_error}");
            }
            return Err(error);
        }
    } else {
        next.save(path)?;
    }
    Ok(next)
}

pub fn render_center(feet: Point, size: f64, height: f32) -> Point {
    feet - Point::new(0.0, f64::from(height) * 0.5 * size)
}

pub fn screen_at(screens: &[Rect], point: Point) -> Option<usize> {
    screens
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            let distance = |rect: Rect| {
                let delta = rect.clamp(point) - point;
                delta.x.hypot(delta.y)
            };
            distance(**a).total_cmp(&distance(**b))
        })
        .map(|(index, _)| index)
}

pub fn neighbor(screens: &[Rect], screen: usize, direction: f64, clearance: f64) -> Option<usize> {
    let current = screens[screen];
    screens
        .iter()
        .enumerate()
        .filter_map(|(index, rect)| {
            let gap = if direction > 0.0 {
                rect.left - current.right
            } else {
                current.left - rect.right
            };
            let overlap = rect.bottom.min(current.bottom) - rect.top.max(current.top);
            (index != screen
                && (-1.0..=100.0).contains(&gap)
                && overlap >= clearance
                && current.bottom >= rect.top + clearance)
                .then_some((index, gap, (rect.bottom - current.bottom).abs()))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1).then(a.2.total_cmp(&b.2)))
        .map(|(index, _, _)| index)
}

pub fn screen_clip(screen: Rect, origin: Point, viewport: Point, scale: f64) -> [u32; 4] {
    let edge = |position: f64, extent: f64| {
        (position * scale)
            .round()
            .clamp(0.0, (extent * scale).round()) as u32
    };
    let left = edge(screen.left - origin.x, viewport.x);
    let top = edge(screen.top - origin.y, viewport.y);
    let right = edge(screen.right - origin.x, viewport.x);
    let bottom = edge(screen.bottom - origin.y, viewport.y);
    [
        left,
        top,
        right.saturating_sub(left),
        bottom.saturating_sub(top),
    ]
}

pub struct Options {
    pub mode: Mode,
    pub model: Option<PathBuf>,
    pub config: Option<PathBuf>,
    pub seed: Option<u64>,
    pub trace: bool,
    pub probe_windows: bool,
    pub hide_after: Option<Duration>,
    pub duration: Option<Duration>,
}

impl Options {
    pub fn parse() -> AppResult<Option<Self>> {
        let mut options = Self {
            mode: Mode::Pet,
            model: None,
            config: None,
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
                Some("--config") => options.config = Some(value.into()),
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

pub struct Simulation {
    pub screen: Rect,
    pub world: World,
    pub critter: Critter,
    pub elapsed: f64,
    pub state_since: f64,
    height: f32,
    next_trace: f64,
    trace: bool,
}

impl Simulation {
    pub fn new(screen: Rect, options: &Options, pet: &Pet) -> Self {
        let seed = options.seed.unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos() as u64
        });
        let world = World::with_size(screen, &[], 1.0, pet.height_points);
        let mut critter = Critter::new(&world, seed);
        critter.walk_speed = pet.walk_speed;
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
            height: pet.height_points,
            next_trace: 0.1,
            trace: options.trace,
        }
    }

    pub fn facing_yaw(&self, pet: &Pet) -> f32 {
        let angle = if matches!(self.critter.state, State::Walk { .. }) {
            pet.walk_yaw
        } else {
            0.68
        };
        self.critter.facing * angle
    }

    pub fn playback_rate(&self, size: f64) -> f64 {
        if matches!(self.critter.state, State::Walk { .. }) {
            1.0 / size
        } else {
            1.0
        }
    }

    pub fn trace_enabled(&self) -> bool {
        self.trace
    }

    pub fn update_world(&mut self, bounds: Rect, windows: &[Window], scale: f64) {
        self.screen = bounds;
        self.world = World::with_size(bounds, windows, scale, self.height);
    }

    pub fn advance(&mut self, elapsed: f64, input: Input, activity: Activity, cursor: Point) {
        let previous = self.critter;
        let elapsed = elapsed.max(self.elapsed);
        self.critter = if activity == Activity::Free {
            behavior::step(&self.world, previous, elapsed - self.elapsed, input)
        } else {
            behavior::step_with_activity(
                &self.world,
                previous,
                elapsed - self.elapsed,
                input,
                activity,
                cursor,
            )
        };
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

pub struct Drag {
    pub offset: Point,
    pub samples: VecDeque<(Instant, Point)>,
}

impl Drag {
    pub fn sample(&mut self, now: Instant, cursor: Point) {
        self.samples.push_back((now, cursor));
        while self
            .samples
            .front()
            .is_some_and(|&(time, _)| now - time > THROW_SAMPLE_TIME)
        {
            self.samples.pop_front();
        }
    }

    pub fn velocity(&self, now: Instant, cursor: Point) -> Point {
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

pub fn demo_action(pet: &Pet, elapsed: f64) -> Action {
    pet.demo_action((elapsed / DEMO_CLIP_SECONDS) as usize)
}

pub fn advance(deadline: Instant, period: Duration, now: Instant) -> Instant {
    let next = deadline + period;
    if next <= now { now + period } else { next }
}

pub fn centered_origin(center: Point, size: Point, scale: f64) -> Point {
    (center - Point::new(size.x / 2.0, size.y / 2.0)).pixel_aligned(scale)
}

pub fn pixels(viewport: Point, scale: f64) -> [u32; 2] {
    [
        (viewport.x * scale).round() as u32,
        (viewport.y * scale).round() as u32,
    ]
}

pub fn make_track(screen: Rect) -> Track {
    Track {
        center: screen.center(),
        straight: (screen.right - screen.left - WINDOW_SIZE - 160.0).clamp(1.0, 640.0),
        radius: ((screen.bottom - screen.top - WINDOW_SIZE) / 2.0).clamp(1.0, 76.0),
    }
}

pub fn edge_margin(height: f32, scale: f64) -> Point {
    Point::new(74.1 * scale, (f64::from(height) * 0.5 + 18.0) * scale)
}

pub fn viewport_size(mode: Mode, track: &Track, scale: f64, height: f32) -> Point {
    let margin = edge_margin(height, scale);
    let side = (WINDOW_SIZE * scale).max(2.0 * (margin.y + 6.0));
    if matches!(mode, Mode::Walk(_)) {
        // Cover the diagnostic path in one viewport except when a drag moves the center.
        Point::new(
            (track.straight + 2.0 * (track.radius + margin.x + 6.0))
                .ceil()
                .max(side),
            (2.0 * (track.radius + margin.y + 6.0)).ceil().max(side),
        )
    } else {
        Point::new(side, side)
    }
}
