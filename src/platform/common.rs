use crate::animation::Action;
use crate::behavior::{self, Critter, Input, State};
use crate::clock::Day;
use crate::model::Pet;
use crate::motion::{Mode, Point, Track, WINDOW_SIZE};
use crate::prop::PropPhase;
use crate::settings::Activity;
use crate::settings::Settings;
use crate::world::{Rect, SurfaceId, Window, World};
use std::{
    collections::VecDeque,
    error::Error,
    ffi::OsString,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub type AppResult<T> = Result<T, Box<dyn Error>>;
pub const USAGE: &str = "Usage: desk-critter [--version] [--mode pet|desktop|60|200|800|idle|still|demo|scenes] [--seed INTEGER] [--trace] [--probe-windows] [--click-through] [--orbit-cursor] [--away SECONDS] [--model PATH.glb] [--config PATH.toml] [--hide-after SECONDS] [--duration SECONDS]";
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
    if matches!(command, super::tray::Command::ClickThrough) {
        // A runtime switch: nothing on disk changes, so a full disk can't refuse it.
        return Ok(next);
    }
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

/// Notes the day of the morning wave in the settings and saves them. A failed write is
/// reported and otherwise let go: the pet still knows it waved today.
pub fn record_greeting(settings: &mut Settings, day: Day, path: &Path) {
    settings.greeted = Some(day);
    if let Err(error) = settings.save(path) {
        eprintln!("desk-critter: could not record the morning greeting: {error}");
    }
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
    /// Starts in watch-only mode, for measuring it; the tray turns it off.
    pub click_through: bool,
    /// For measuring the gaze: a cursor circling the head stands in for the real one.
    pub orbit_cursor: bool,
    /// For measuring sleep: how long a still cursor takes to send the pet to sleep.
    pub away: Option<Duration>,
    pub hide_after: Option<Duration>,
    pub duration: Option<Duration>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            mode: Mode::Pet,
            model: None,
            config: None,
            seed: None,
            trace: false,
            probe_windows: false,
            click_through: false,
            orbit_cursor: false,
            away: None,
            hide_after: None,
            duration: None,
        }
    }
}

impl Options {
    #[cfg(target_os = "macos")]
    pub fn parse() -> AppResult<Option<Self>> {
        Self::parse_from(std::env::args_os().skip(1))
    }

    /// `None` means the caller asked for the usage text.
    pub fn parse_from(args: impl IntoIterator<Item = OsString>) -> AppResult<Option<Self>> {
        let mut options = Self::default();
        let mut args = args.into_iter();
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
            if flag == "--click-through" {
                options.click_through = true;
                continue;
            }
            if flag == "--orbit-cursor" {
                options.orbit_cursor = true;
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
                        "scenes" => Mode::Scenes,
                        _ => return Err(USAGE.into()),
                    }
                }
                Some("--config") => options.config = Some(value.into()),
                Some("--model") => options.model = Some(value.into()),
                Some("--seed") => {
                    options.seed = Some(value.to_str().ok_or(USAGE)?.parse().map_err(|_| USAGE)?);
                }
                Some("--duration" | "--hide-after" | "--away") => {
                    let seconds = value
                        .to_str()
                        .ok_or(USAGE)?
                        .parse::<u32>()
                        .map_err(|_| USAGE)?;
                    let time = Some(Duration::from_secs(u64::from(seconds)));
                    match flag.to_str() {
                        Some("--duration") => options.duration = time,
                        Some("--away") => options.away = time,
                        _ => options.hide_after = time,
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

    pub fn animation_phase(&self) -> Option<(f64, f64)> {
        let pet = self.critter;
        if let Some(fidget) = pet.fidget() {
            return Some((fidget.elapsed, 1.0));
        }
        if let State::Rise(remaining) = pet.state {
            return Some((remaining, -1.0));
        }
        if let State::Peek { remaining, .. } = pet.state {
            return pet
                .body
                .peek_seconds
                .map(|duration| (duration - remaining, 1.0));
        }
        if let Some(cue) = pet.scene_cue() {
            return Some((cue.animation_time, 0.0));
        }
        if let Some(phase) = pet.prop_phase() {
            return Some((phase.elapsed, 1.0));
        }
        match pet.state {
            State::Ride { phase, .. } => {
                return Some((phase, if pet.ride_holding() { 0.0 } else { 1.0 }));
            }
            State::Stretch(elapsed) => return Some((elapsed, 1.0)),
            State::Hang { elapsed, .. }
            | State::React { elapsed, .. }
            | State::Wake { elapsed, .. } => return Some((elapsed, 1.0)),
            // A seated pet lies back from the end of the sit, then breathes in a loop.
            State::Sleep { elapsed, entry, .. } => {
                return Some((
                    if elapsed < entry {
                        elapsed
                    } else {
                        elapsed - entry
                    },
                    1.0,
                ));
            }
            State::Hesitate { remaining, .. } => {
                return pet
                    .body
                    .hesitate_seconds
                    .map(|duration| (duration - remaining, 1.0));
            }
            _ => {}
        }
        let top = pet.body.climb_top?;
        let size = self.world.size;
        let speed = pet.body.climb_speed * size;
        match pet.state {
            State::Traverse {
                elapsed,
                down: false,
            } => Some((elapsed, 1.0)),
            State::Traverse {
                elapsed,
                down: true,
            } => Some((top.duration - elapsed.max(0.0), -1.0)),
            State::Climb(origin) => Some(((origin - pet.feet.y) / speed, 1.0 / size)),
            State::Descend { origin } => Some(((origin - pet.feet.y) / speed, -1.0 / size)),
            _ => None,
        }
    }

    pub fn rendered_feet(&self, elapsed: f64) -> Point {
        let pet = self.critter;
        if pet.body.climb_top.is_none() || !matches!(pet.state, State::Climb(_)) {
            return pet.feet;
        }
        // During the turn and crossfade, an intermediate limb pose may bow farther toward
        // the wall than either clip. Ease away briefly, with no offset at either endpoint.
        let t = ((elapsed - self.state_since) / crate::animation::FADE).clamp(0.0, 1.0);
        let blend = t * t * (3.0 - 2.0 * t);
        let padding = pet.body.wall_gap * self.world.size * 0.28 * (blend * (1.0 - blend)).sqrt();
        pet.feet - Point::new(f64::from(pet.facing) * padding, 0.0)
    }

    pub fn shadow(&self) -> f32 {
        self.shadow
    }

    /// A finished rest animation can keep its last frame once the shadow is settled.
    pub fn holds_pose(&self, elapsed: f64, clip_seconds: f64) -> bool {
        self.critter.state.holds_final_pose()
            && (matches!(self.critter.state, State::Seated(_))
                || elapsed - self.state_since >= clip_seconds)
            && self.shadow == self.critter.state.shadow()
    }

    pub fn trace_enabled(&self) -> bool {
        self.trace
    }

    pub fn update_world(&mut self, bounds: Rect, windows: &[Window], scale: f64) {
        if self.screen != bounds || (self.world.size != scale && self.critter.scene_cue().is_some())
        {
            self.critter.cancel_prop();
        }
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
                || self.critter.fidget().map(|fidget| fidget.index)
                    != previous.fidget().map(|fidget| fidget.index)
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
    let fidget = critter
        .fidget()
        .map_or(String::new(), |fidget| format!(" fidget={}", fidget.index));
    println!(
        "t={elapsed:.3} state={}{fidget} feet={:.2},{:.2} support={support}",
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

fn demo_slot(pet: &Pet, index: usize) -> (Action, Option<crate::prop::PropKind>, f64) {
    let action = pet.demo_action(index);
    let kind = pet.prop_for_clip(action.clip);
    // One-shots play to their last key, however long; loops get the usual slot.
    let duration = if action.repeat || pet.body.props.iter().all(Option::is_none) {
        DEMO_CLIP_SECONDS
    } else {
        DEMO_CLIP_SECONDS.max(f64::from(pet.rig.clips[action.clip].duration))
    };
    (action, kind, duration)
}

pub fn demo_cycle(pet: &Pet) -> f64 {
    (0..pet.demo_len())
        .map(|index| demo_slot(pet, index).2)
        .sum()
}

pub fn demo_action(pet: &Pet, elapsed: f64) -> (Action, Option<PropPhase>) {
    let mut time = elapsed.rem_euclid(demo_cycle(pet));
    for index in 0..pet.demo_len() {
        let (action, kind, duration) = demo_slot(pet, index);
        if time < duration {
            return (
                action,
                kind.map(|kind| PropPhase {
                    kind,
                    elapsed: time,
                }),
            );
        }
        time -= duration;
    }
    (pet.demo_action(0), None)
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
    use super::super::tray::Command;
    use super::*;
    use crate::animation::Animator;
    use crate::model::{Asset, Vertex};
    use glam::{Mat4, Vec3};
    use std::{cell::RefCell, fs};

    const MAIN: Rect = Rect {
        left: 0.0,
        top: 0.0,
        right: 1920.0,
        bottom: 1080.0,
    };
    const SIDE: Rect = Rect {
        left: 1920.0,
        top: 200.0,
        right: 3200.0,
        bottom: 1000.0,
    };
    const CLEARANCE: f64 = 148.0;

    fn parse(args: &[&str]) -> AppResult<Option<Options>> {
        Options::parse_from(args.iter().map(OsString::from))
    }

    fn scratch(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("desk-critter-{}-{name}", std::process::id()))
    }

    #[test]
    fn demo_keeps_each_one_shot_slot_open_through_its_last_key() {
        let pet = Asset::load(None).unwrap().pet;
        let mut elapsed = 0.0;
        let props = pet.body.props.iter().flatten().count();
        let fidgets = pet.body.fidgets.iter().flatten().count();
        assert_eq!(fidgets, 8);
        for index in 0..pet.demo_len() - props - fidgets {
            let action = pet.demo_action(index);
            let duration = f64::from(pet.rig.clips[action.clip].duration);
            let (shown, _) = demo_action(&pet, elapsed + 0.001);
            assert_eq!(shown.clip, action.clip);
            if !action.repeat {
                // The stretch runs past the usual two seconds and still ends on its last key.
                let (last, _) = demo_action(&pet, elapsed + duration - 0.001);
                assert_eq!(
                    last.clip, action.clip,
                    "{}",
                    pet.rig.clips[action.clip].name
                );
            }
            elapsed += if action.repeat {
                DEMO_CLIP_SECONDS
            } else {
                DEMO_CLIP_SECONDS.max(duration)
            };
        }
        for kind in crate::prop::PropKind::ALL {
            let Some(motion) = pet.body.props[kind as usize] else {
                continue;
            };
            let (action, start) = demo_action(&pet, elapsed + 0.001);
            assert_eq!(pet.rig.clips[action.clip].name, kind.name());
            assert!(!action.repeat);
            assert_eq!(start.unwrap().kind, kind);
            let (_, end) = demo_action(&pet, elapsed + motion.seconds - 0.001);
            let end = end.unwrap();
            assert_eq!(end.kind, kind);
            assert!((end.elapsed - motion.seconds + 0.001).abs() < 1e-9);
            elapsed += DEMO_CLIP_SECONDS.max(motion.seconds);
        }
        // The fidgets come last, each played once to its last key.
        for seconds in pet.body.fidgets.iter().flatten() {
            let (action, phase) = demo_action(&pet, elapsed + 0.001);
            assert!(!action.repeat && phase.is_none());
            let (last, _) = demo_action(&pet, elapsed + seconds - 0.001);
            assert_eq!(last.clip, action.clip);
            assert!((f64::from(pet.rig.clips[action.clip].duration) - seconds).abs() < 1e-6);
            elapsed += DEMO_CLIP_SECONDS.max(*seconds);
        }
        assert!(demo_action(&pet, elapsed + 0.001).1.is_none());
    }

    #[test]
    fn a_point_belongs_to_the_display_containing_or_nearest_to_it() {
        let screens = [MAIN, SIDE];
        assert_eq!(screen_at(&screens, Point::new(10.0, 10.0)), Some(0));
        assert_eq!(screen_at(&screens, Point::new(2500.0, 600.0)), Some(1));
        // Above the shorter display, which is still closer than the main one.
        assert_eq!(screen_at(&screens, Point::new(2500.0, 50.0)), Some(1));
        assert_eq!(screen_at(&screens, Point::new(1930.0, 50.0)), Some(0));
        assert_eq!(screen_at(&[], Point::default()), None);
    }

    #[test]
    fn neighbors_adjoin_in_the_walking_direction_with_room_to_stand() {
        let screens = [MAIN, SIDE];
        assert_eq!(neighbor(&screens, 0, 1.0, CLEARANCE), Some(1));
        assert_eq!(neighbor(&screens, 0, -1.0, CLEARANCE), None);
        assert_eq!(neighbor(&screens, 1, -1.0, CLEARANCE), Some(0));

        let apart = |gap| Rect {
            left: MAIN.right + gap,
            right: MAIN.right + gap + 1280.0,
            ..SIDE
        };
        assert_eq!(neighbor(&[MAIN, apart(100.0)], 0, 1.0, CLEARANCE), Some(1));
        assert_eq!(neighbor(&[MAIN, apart(101.0)], 0, 1.0, CLEARANCE), None);

        // Only 100 points of shared height: the pet would not fit through.
        let low = Rect {
            top: 980.0,
            bottom: 2000.0,
            ..SIDE
        };
        assert_eq!(neighbor(&[MAIN, low], 0, 1.0, CLEARANCE), None);

        // Of two displays stacked on that side, take the one whose ground is closer.
        let upper = Rect {
            top: -600.0,
            bottom: 480.0,
            ..SIDE
        };
        let lower = Rect {
            top: 480.0,
            bottom: 1560.0,
            ..SIDE
        };
        assert_eq!(neighbor(&[MAIN, upper, lower], 0, 1.0, CLEARANCE), Some(2));
    }

    #[test]
    fn the_clip_is_the_part_of_the_window_on_its_display_in_pixels() {
        let viewport = Point::new(320.0, 320.0);
        let inside = screen_clip(MAIN, Point::new(100.0, 100.0), viewport, 2.0);
        assert_eq!(inside, [0, 0, 640, 640]);
        let over_the_corner = screen_clip(MAIN, Point::new(-20.0, 900.0), viewport, 1.5);
        assert_eq!(over_the_corner, [30, 0, 450, 270]);
        let off_screen = screen_clip(MAIN, Point::new(2000.0, 0.0), viewport, 1.0);
        assert_eq!(off_screen, [0, 0, 0, 320]);
    }

    #[test]
    fn deadlines_keep_their_cadence_and_restart_after_a_stall() {
        let start = Instant::now();
        let period = Duration::from_millis(16);
        assert_eq!(advance(start, period, start), start + period);
        assert_eq!(
            advance(start, period, start + Duration::from_millis(100)),
            start + Duration::from_millis(116)
        );
    }

    #[test]
    fn throw_velocity_uses_the_recent_pointer_path_within_limits() {
        let at = |milliseconds| Duration::from_millis(milliseconds);
        let close = |velocity: Point, x: f64, y: f64| {
            (velocity.x - x).abs() < 1e-9 && (velocity.y - y).abs() < 1e-9
        };
        let start = Instant::now();
        let mut drag = Drag {
            offset: Point::default(),
            samples: VecDeque::new(),
        };
        assert_eq!(drag.velocity(start, Point::new(5.0, 5.0)), Point::default());

        drag.sample(start, Point::default());
        // A release within 25 ms has no usable direction.
        let twitch = drag.velocity(start + at(20), Point::new(50.0, 0.0));
        assert_eq!(twitch, Point::default());

        let lifted = Point::new(10.0, -20.0);
        drag.sample(start + at(100), lifted);
        assert!(close(drag.velocity(start + at(100), lifted), 100.0, -200.0));

        // The first sample is now older than the 115 ms window.
        let moved = Point::new(40.0, -20.0);
        drag.sample(start + at(200), moved);
        assert_eq!(drag.samples.len(), 2);
        assert!(close(drag.velocity(start + at(200), moved), 300.0, 0.0));
        let flick = drag.velocity(start + at(200), Point::new(1000.0, -1000.0));
        assert_eq!(flick, Point::new(850.0, -800.0));
    }

    #[test]
    fn the_window_fits_the_pet_or_the_whole_diagnostic_track() {
        assert_eq!(edge_margin(140.0, 1.0), Point::new(74.1, 88.0));
        let track = make_track(MAIN);
        assert_eq!(track.center, MAIN.center());
        assert_eq!((track.straight, track.radius), (640.0, 76.0));

        let side = |mode, scale, height| viewport_size(mode, &track, scale, height);
        assert_eq!(side(Mode::Pet, 1.0, 140.0), Point::new(320.0, 320.0));
        assert_eq!(side(Mode::Pet, 1.25, 140.0), Point::new(400.0, 400.0));
        // A tall pet grows the window past its default size.
        assert_eq!(side(Mode::Still, 1.0, 400.0), Point::new(448.0, 448.0));
        assert_eq!(side(Mode::Walk(200), 1.0, 140.0), Point::new(953.0, 340.0));

        assert_eq!(pixels(Point::new(320.0, 320.0), 1.5), [480, 480]);
        let origin = centered_origin(Point::new(100.3, 50.2), Point::new(320.0, 320.0), 2.0);
        assert_eq!(origin, Point::new(-59.5, -110.0));
        assert_eq!(
            render_center(Point::new(500.0, 1080.0), 1.25, 140.0),
            Point::new(500.0, 992.5)
        );
    }

    #[test]
    fn arguments_select_the_mode_and_diagnostics() {
        let defaults = parse(&[]).unwrap().unwrap();
        assert_eq!(defaults.mode, Mode::Pet);
        assert!(!defaults.trace && !defaults.probe_windows && !defaults.click_through);
        assert!(!defaults.orbit_cursor && defaults.away.is_none());
        assert!(defaults.seed.is_none() && defaults.model.is_none() && defaults.config.is_none());
        assert!(defaults.hide_after.is_none() && defaults.duration.is_none());

        let options = parse(&[
            "--mode",
            "200",
            "--seed",
            "7",
            "--trace",
            "--probe-windows",
            "--click-through",
            "--orbit-cursor",
            "--away",
            "20",
            "--model",
            "pet.glb",
            "--config",
            "settings.toml",
            "--hide-after",
            "3",
            "--duration",
            "10",
        ])
        .unwrap()
        .unwrap();
        assert_eq!(options.mode, Mode::Walk(200));
        assert_eq!(options.seed, Some(7));
        assert!(options.trace && options.probe_windows && options.click_through);
        assert!(options.orbit_cursor);
        assert_eq!(options.away, Some(Duration::from_secs(20)));
        assert_eq!(options.model, Some(PathBuf::from("pet.glb")));
        assert_eq!(options.config, Some(PathBuf::from("settings.toml")));
        assert_eq!(options.hide_after, Some(Duration::from_secs(3)));
        assert_eq!(options.duration, Some(Duration::from_secs(10)));

        for (name, mode) in [
            ("pet", Mode::Pet),
            ("desktop", Mode::Desktop),
            ("60", Mode::Walk(60)),
            ("800", Mode::Walk(800)),
            ("idle", Mode::Idle),
            ("still", Mode::Still),
            ("demo", Mode::Demo),
            ("scenes", Mode::Scenes),
        ] {
            assert_eq!(parse(&["--mode", name]).unwrap().unwrap().mode, mode);
        }
    }

    #[test]
    fn help_and_malformed_arguments_show_the_usage() {
        assert!(parse(&["--help"]).unwrap().is_none());
        assert!(parse(&["--trace", "-h"]).unwrap().is_none());
        for arguments in [
            &["--mode"][..],
            &["--mode", "fast"],
            &["--seed", "seven"],
            &["--duration", "1.5"],
            &["--bogus", "1"],
            &["pet"],
        ] {
            let error = parse(arguments).err().expect("malformed arguments");
            assert_eq!(error.to_string(), USAGE);
        }
    }

    #[test]
    fn commands_are_saved_and_register_login_only_when_it_changes() {
        let folder = scratch("saved");
        let path = folder.join("settings.toml");
        let calls = RefCell::new(Vec::new());
        let login = |enabled| {
            calls.borrow_mut().push(enabled);
            Ok(())
        };
        let paused = apply_command(Settings::default(), Command::Pause, &path, login).unwrap();
        assert!(paused.paused && calls.borrow().is_empty());
        assert_eq!(load_settings(&path), paused);

        let at_login = apply_command(paused, Command::Login, &path, login).unwrap();
        assert!(at_login.start_at_login && at_login.paused);
        assert_eq!(*calls.borrow(), [true]);
        assert_eq!(load_settings(&path), at_login);

        // A refused registration leaves the saved settings alone.
        let refused = apply_command(at_login, Command::Login, &path, |_| Err("denied".into()));
        assert!(refused.is_err());
        assert_eq!(load_settings(&path), at_login);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn click_through_toggles_at_runtime_without_touching_the_settings_file() {
        // The settings folder can't be created, yet the switch still applies both ways.
        let blocker = scratch("watch-only");
        fs::write(&blocker, b"").unwrap();
        let path = blocker.join("settings.toml");
        let refuse = |_| Err("login must not change".into());
        let on = apply_command(Settings::default(), Command::ClickThrough, &path, refuse).unwrap();
        assert!(on.click_through);
        assert_eq!(
            on,
            Settings {
                click_through: true,
                ..Settings::default()
            }
        );
        let off = apply_command(on, Command::ClickThrough, &path, refuse).unwrap();
        assert_eq!(off, Settings::default());
        assert!(!path.exists());
        fs::remove_file(&blocker).unwrap();

        // Saving another setting leaves the switch on for this run but off on disk.
        let folder = scratch("watch-only-saved");
        let path = folder.join("settings.toml");
        let paused = apply_command(on, Command::Pause, &path, refuse).unwrap();
        assert!(paused.click_through && paused.paused);
        assert!(!load_settings(&path).click_through);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn the_greeting_day_is_saved_with_the_settings_and_a_failed_write_is_let_go() {
        let day = Day::new(2026, 12, 9).unwrap();
        let folder = scratch("greeted");
        let path = folder.join("settings.toml");
        let mut settings = Settings {
            paused: true,
            ..Settings::default()
        };
        record_greeting(&mut settings, day, &path);
        assert_eq!(settings.greeted, Some(day));
        assert_eq!(load_settings(&path), settings);
        // A later setting keeps the day.
        let resumed = apply_command(settings, Command::Pause, &path, |_| Ok(())).unwrap();
        assert_eq!(load_settings(&path).greeted, Some(day));
        assert!(!resumed.paused);
        fs::remove_dir_all(&folder).unwrap();

        // Where the file can't be written, the day is still kept for this run.
        let blocker = scratch("greeted-blocked");
        fs::write(&blocker, b"").unwrap();
        let mut settings = Settings::default();
        record_greeting(&mut settings, day, &blocker.join("settings.toml"));
        assert_eq!(settings.greeted, Some(day));
        fs::remove_file(&blocker).unwrap();
    }

    #[test]
    fn a_failed_save_rolls_the_login_registration_back() {
        // A file where the settings folder belongs makes the save fail.
        let blocker = scratch("blocked");
        fs::write(&blocker, b"").unwrap();
        let calls = RefCell::new(Vec::new());
        let result = apply_command(
            Settings::default(),
            Command::Login,
            &blocker.join("settings.toml"),
            |enabled| {
                calls.borrow_mut().push(enabled);
                Ok(())
            },
        );
        assert!(result.is_err());
        assert_eq!(*calls.borrow(), [true, false]);
        fs::remove_file(&blocker).unwrap();
    }

    fn options() -> Options {
        Options {
            seed: Some(42),
            ..Options::default()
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
        let Asset { pet, vertices, .. } = Asset::load_bundled_body().unwrap();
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
                if let Some((phase, rate)) = sim.animation_phase() {
                    animator.set_phase(phase, rate, elapsed);
                } else {
                    animator.set_rate(sim.playback_rate(size), elapsed);
                }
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
                let front =
                    sim.rendered_feet(elapsed).x + f64::from(front * pet.points_per_unit) * size;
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
