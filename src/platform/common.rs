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
    shadow: f32,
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
        critter.body = pet.body;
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
            shadow: critter.state.shadow(),
            height: pet.height_points,
            next_trace: 0.1,
            trace: options.trace,
        }
    }

    pub fn facing_yaw(&self, pet: &Pet) -> f32 {
        self.critter.yaw(pet.walk_yaw)
    }

    /// Walking and climbing clips slow down on a larger pet so planted feet and hands keep
    /// still against the desktop at the same speed in points.
    pub fn playback_rate(&self, size: f64) -> f64 {
        if matches!(self.critter.state, State::Walk { .. } | State::Climb(_)) {
            1.0 / size
        } else {
            1.0
        }
    }

    pub fn shadow(&self) -> f32 {
        self.shadow
    }

    /// A finished sit, with its shadow settled, keeps the same picture until something changes.
    pub fn holds_pose(&self, elapsed: f64, clip_seconds: f64) -> bool {
        matches!(self.critter.state, State::Sit(_))
            && elapsed - self.state_since >= clip_seconds
            && self.shadow == self.critter.state.shadow()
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
        self.shadow =
            behavior::fade_shadow(self.shadow, self.critter.state, elapsed - self.elapsed);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animation::Animator;
    use crate::model::{Asset, Vertex};
    use glam::{Mat4, Vec3};

    fn options() -> Options {
        Options {
            mode: Mode::Pet,
            model: None,
            config: None,
            seed: Some(42),
            trace: false,
            probe_windows: false,
            hide_after: None,
            duration: None,
        }
    }

    fn skinned(palette: &[Mat4], vertex: &Vertex) -> Vec3 {
        vertex
            .joints
            .iter()
            .zip(vertex.weights)
            .map(|(&joint, weight)| {
                palette[usize::from(joint)].transform_point3(vertex.position.into()) * weight
            })
            .sum()
    }

    /// Walks Naiwa up to a window's left side and climbs it the way the platforms present it:
    /// yaw turning at most 10 radians a second and clips cross-fading. Every frame, the
    /// rendered model's front stays outside the window; once side-on it touches the edge.
    #[test]
    fn rendered_climber_touches_the_window_edge_without_reaching_into_it() {
        let Asset { pet, vertices, .. } = Asset::load(None).unwrap();
        let screen = Rect {
            left: 0.0,
            top: 24.0,
            right: 1_440.0,
            bottom: 900.0,
        };
        let window = Window {
            id: 3,
            rect: Rect::from_origin_size(Point::new(500.0, 420.0), Point::new(300.0, 520.0)),
        };
        for size in [0.75, 1.0, 1.25] {
            let mut sim = Simulation::new(screen, &options(), &pet);
            sim.update_world(screen, &[window], size);
            let gap = pet.body.wall_gap * size;
            sim.critter.feet.x = window.rect.left - gap - 90.0;
            sim.critter.state = State::Walk {
                target: window.rect.left - gap,
                wall: Some(SurfaceId {
                    window: Some(window.id),
                    edge: crate::world::Edge::Left,
                }),
            };
            let mut yaw = sim.facing_yaw(&pet);
            let mut animator = Animator::new(&pet.rig, pet.action("walk", true));
            let mut closest = f64::MAX;
            let mut side_on = 0;
            for frame in 1..=360 {
                let elapsed = f64::from(frame) / 60.0;
                sim.advance(elapsed, Input::Free, Activity::Free, Point::default());
                yaw += (sim.facing_yaw(&pet) - yaw).clamp(-10.0 / 60.0, 10.0 / 60.0);
                let (name, repeat) = sim.critter.state.animation();
                animator.select(&pet.rig, pet.action(name, repeat), elapsed, None);
                animator.set_rate(sim.playback_rate(size), elapsed);
                if !matches!(sim.critter.state, State::Climb(_)) {
                    if side_on > 0 {
                        break;
                    }
                    continue;
                }
                let palette = animator.sample(&pet.rig, elapsed);
                let (sin, cos) = yaw.sin_cos();
                let front = vertices
                    .iter()
                    .map(|vertex| {
                        let point = skinned(palette, vertex) - pet.origin;
                        cos * point.x + sin * point.z
                    })
                    .fold(f32::MIN, f32::max);
                let front = sim.critter.feet.x + f64::from(front * pet.points_per_unit) * size;
                assert!(
                    front <= window.rect.left + 1e-3,
                    "size {size}: front at {front} reaches into the window at frame {frame}"
                );
                closest = closest.min(window.rect.left - front);
                let settled = yaw == sim.facing_yaw(&pet) && !animator.is_fading();
                if settled {
                    side_on += 1;
                    assert!(
                        window.rect.left - front <= size + 1e-3,
                        "size {size}: front {front} is off the window edge at frame {frame}"
                    );
                }
            }
            assert!(
                side_on > 60,
                "size {size}: climbed side-on for {side_on} frames"
            );
            assert!(closest < size, "size {size}: closest {closest}");
        }
    }

    #[test]
    fn shadow_fades_out_on_the_wall_and_holding_waits_for_it() {
        let Asset { pet, .. } = Asset::load(None).unwrap();
        let screen = Rect {
            left: 0.0,
            top: 24.0,
            right: 1_440.0,
            bottom: 900.0,
        };
        let mut sim = Simulation::new(screen, &options(), &pet);
        assert_eq!(sim.shadow(), 1.0);
        let lifted = Input::Hold(sim.critter.feet - Point::new(0.0, 100.0));
        sim.advance(0.05, lifted, Activity::Free, Point::default());
        assert!(sim.shadow() > 0.0 && sim.shadow() < 1.0);
        sim.advance(0.2, lifted, Activity::Free, Point::default());
        assert_eq!(sim.shadow(), 0.0);
        // A sit that begins while the shadow is still fading in is not frozen yet.
        let feet = sim.critter.feet;
        sim.critter.relocate(&sim.world, feet, true);
        sim.critter.state = State::Sit(5.0);
        sim.advance(0.25, Input::Free, Activity::Free, Point::default());
        assert!(!sim.holds_pose(10.0, 0.0));
        sim.advance(0.5, Input::Free, Activity::Free, Point::default());
        assert!(sim.holds_pose(10.0, 0.0));
        assert_eq!(sim.playback_rate(1.25), 1.0);
        sim.critter.state = State::Climb(screen.top);
        assert_eq!(sim.playback_rate(1.25), 0.8);
    }
}
