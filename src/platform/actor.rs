use super::common::{
    Drag, Options, PREVIEW_YAW, Simulation, demo_action, demo_cycle, edge_margin, make_track,
    neighbor, render_center, screen_at, viewport_size,
};
use crate::animation::Animator;
use crate::attention::{
    self, AWAY, Cursor, Gaze, LOOK_LINGER, LOOK_RANGE, NIGHT_AWAY, STARTLE_REST, Strokes, Swings,
    TICKLE_AFTER,
};
use crate::behavior::{self, Input, Reaction, State};
use crate::clock::{Day, LocalTime};
use crate::model::Pet;
use crate::motion::{Mode, Point, Track};
use crate::prop::{PropKind, PropPhase};
use crate::scene::{self, Cue};
use crate::scene_art::SceneArt;
use crate::settings::Activity;
use crate::world::{self, GROUND, Rect, Window};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

const DRAG_DISTANCE: f64 = 5.0;
const POKE_TIME: Duration = Duration::from_millis(250);
/// Where the head is above the feet, in body heights, standing and sitting.
const HEAD_STANDING: f64 = 0.82;
const HEAD_SITTING: f64 = 0.6;
/// A startled pet looks where the cursor went, starting this far into the start.
const STARTLE_GLANCE: f64 = 0.35;
/// Seconds it keeps looking there, and how far ahead along the cursor's path it looks.
const GLANCE_SECONDS: f64 = 1.4;
const GLANCE_AHEAD: f64 = 0.5;
/// Seconds between readings of the local clock.
const CLOCK_PERIOD: f64 = 1.0;

/// Reads the local clock; the platforms supply it.
pub type Clock = fn() -> Option<LocalTime>;

#[derive(Clone, Copy)]
struct Press {
    at: Instant,
    cursor: Point,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Preview {
    Rain,
    Door,
    Butterfly,
    /// Asleep on its back, with the "Z z".
    Doze,
    /// Staggering about with stars over the head.
    Dizzy,
}

/// Seconds of sleep the preview shows, and the pause after each scene.
const DOZE_PREVIEW: f64 = 5.4;
const PREVIEW_GAP: f64 = 0.7;

/// The scenes the previews play in turn, with their lengths: the ones the pet has clips for.
fn previews(pet: &Pet) -> impl Iterator<Item = (Preview, f64)> {
    [
        (Preview::Rain, pet.body.rain.then_some(scene::RAIN_END)),
        (Preview::Door, pet.body.door.then_some(scene::DOOR_END)),
        (
            Preview::Butterfly,
            pet.body.butterfly.then_some(scene::BUTTERFLY_END),
        ),
        (Preview::Doze, pet.body.lie_sleep.map(|_| DOZE_PREVIEW)),
        (Preview::Dizzy, pet.body.reactions[Reaction::Dizzy as usize]),
    ]
    .into_iter()
    .filter_map(|(preview, length)| length.map(|length| (preview, length)))
}

fn preview_scene(pet: &Pet, mut time: f64) -> Option<(Preview, f64)> {
    time -= 0.5;
    for (preview, length) in previews(pet) {
        if (0.0..length).contains(&time) {
            return Some((preview, time));
        }
        time -= length + PREVIEW_GAP;
    }
    None
}

fn preview_length(pet: &Pet) -> f64 {
    0.5 + previews(pet)
        .map(|(_, length)| length + PREVIEW_GAP)
        .sum::<f64>()
}

/// The pet as both platforms present it: behavior, pose and drag state, in the
/// desktop units of the display it is on. Nothing here touches a window or the GPU.
pub struct Actor {
    pub pet: Pet,
    pub animator: Animator,
    pub simulation: Option<Simulation>,
    pub drag: Option<Drag>,
    press: Option<Press>,
    pub mode: Mode,
    pub track: Track,
    pub center: Point,
    pub viewport: Point,
    pub yaw: f32,
    pub pose_time: f64,
    /// The animation time of the frame on screen while the pose is held.
    pub still_pose_time: Option<f64>,
    last_demo_clip: Option<usize>,
    demo_prop_phase: Option<PropPhase>,
    skipped_demo_prop: Option<PropKind>,
    demo_cycle: f64,
    demo_scene: Option<Cue>,
    preview: Option<Preview>,
    skipped_preview: Option<Preview>,
    downpour: bool,
    click_through: bool,
    cursor: Cursor,
    gaze: Gaze,
    strokes: Strokes,
    swings: Swings,
    /// Where a cursor rushing past went, and until when the pet looks there.
    glance: Option<(Point, f64)>,
    startled_at: f64,
    /// Seconds of a still cursor before the pet falls asleep, when a diagnostic sets it;
    /// otherwise by the time of day.
    away: Option<f64>,
    /// Diagnostics: a cursor circling slowly about the head stands in for the real one.
    orbit: bool,
    clock: Option<Clock>,
    /// The last clock reading, and when it was taken.
    now: Option<LocalTime>,
    clock_read: Option<f64>,
    /// The day of the last morning wave, and a new one the platform has yet to save.
    greeted: Option<Day>,
    greeting: Option<Day>,
    /// The windows in the last snapshot; none until one arrives after starting or resuming.
    known_windows: Option<Vec<u32>>,
}

impl Actor {
    pub fn new(pet: Pet, options: &Options, screen: Rect, size: f64) -> Self {
        let mode = options.mode;
        let mut simulation = matches!(mode, Mode::Pet | Mode::Desktop)
            .then(|| Simulation::new(screen, options, &pet));
        if let Some(sim) = &mut simulation {
            sim.update_world(screen, &[], size);
            sim.critter.relocate(&sim.world, sim.critter.feet, true);
        }
        let track = make_track(screen);
        let center = if matches!(mode, Mode::Walk(_)) {
            track.position(0.0)
        } else if let Some(sim) = &simulation {
            render_center(sim.critter.feet, size, pet.height_points)
        } else {
            track.center
        };
        let viewport = viewport_size(mode, &track, size, pet.height_points);
        let demo_cycle = if mode == Mode::Demo {
            demo_cycle(&pet)
        } else {
            0.0
        };
        let action = match mode {
            Mode::Demo => demo_action(&pet, 0.0).0,
            Mode::Walk(_) => pet.action("walk", true),
            _ => pet.action("idle", true),
        };
        let animator = Animator::new(&pet.rig, action);
        let yaw = simulation
            .as_ref()
            .map_or(PREVIEW_YAW, |sim| sim.facing_yaw(&pet));
        Self {
            pet,
            animator,
            simulation,
            drag: None,
            press: None,
            mode,
            track,
            center,
            viewport,
            yaw,
            pose_time: 0.0,
            still_pose_time: (mode == Mode::Still).then_some(0.0),
            last_demo_clip: None,
            demo_prop_phase: None,
            skipped_demo_prop: None,
            demo_cycle,
            demo_scene: None,
            preview: None,
            skipped_preview: None,
            downpour: false,
            click_through: false,
            cursor: Cursor::default(),
            gaze: Gaze::default(),
            strokes: Strokes::default(),
            swings: Swings::default(),
            glance: None,
            startled_at: f64::NEG_INFINITY,
            away: options.away.map(|away| away.as_secs_f64()),
            orbit: options.orbit_cursor,
            clock: None,
            now: None,
            clock_read: None,
            greeted: None,
            greeting: None,
            known_windows: None,
        }
    }

    /// Gives the pet the local clock and the day it last waved good morning.
    pub fn keep_time(&mut self, clock: Clock, greeted: Option<Day>) {
        self.clock = Some(clock);
        self.greeted = greeted;
        self.clock_read = None;
    }

    /// The day of a morning wave that has just started, once, for the platform to save.
    pub fn take_greeting(&mut self) -> Option<Day> {
        self.greeting.take()
    }

    fn night(&self) -> bool {
        self.now.is_some_and(LocalTime::night)
    }

    /// Reads the local clock about once a second.
    fn read_clock(&mut self, elapsed: f64) {
        let Some(clock) = self.clock else {
            return;
        };
        if self
            .clock_read
            .is_some_and(|at| (0.0..CLOCK_PERIOD).contains(&(elapsed - at)))
        {
            return;
        }
        self.clock_read = Some(elapsed);
        self.now = clock();
    }

    /// Takes a window snapshot the platform has just read, in the simulation's units. The
    /// first one after starting or resuming only sets the baseline; after that, a window
    /// that appears on the pet's display draws a look. Returns whether the state changed.
    pub fn observe_windows(&mut self, windows: &[Window], activity: Activity) -> bool {
        let ids = windows.iter().map(|window| window.id).collect();
        let Some(before) = self.known_windows.replace(ids) else {
            return false;
        };
        let held = self.pointer_held();
        let Some(sim) = &mut self.simulation else {
            return false;
        };
        if activity != Activity::Free || held {
            return false;
        }
        world::appeared(&before, windows, sim.screen)
            .is_some_and(|window| sim.critter.notice(&sim.world, window))
    }

    /// Forgets the window snapshot while the pet is paused or hidden, so windows opened
    /// meanwhile are not taken for new ones.
    pub fn forget_windows(&mut self) {
        self.known_windows = None;
    }

    /// The diagnostic cursor: once round the head every ten seconds, a body height out.
    fn orbit_cursor(&self, elapsed: f64, size: f64) -> Option<Point> {
        let sim = self.simulation.as_ref().filter(|_| self.orbit)?;
        let height = f64::from(self.pet.height_points) * size;
        let angle = elapsed * std::f64::consts::TAU / 10.0;
        let head = sim.critter.feet - Point::new(0.0, HEAD_STANDING * height);
        Some(head + Point::new(height * angle.cos(), height * angle.sin()))
    }

    /// Takes the 30 Hz cursor reading the platform makes anyway: `over_head` says whether
    /// it lies on the pet's head as last drawn. Wakes or puts the pet to sleep, and
    /// starts a startle, a nuzzle or a ticklish roll. Returns whether the pet's state
    /// changed, so the platform can draw it without waiting for a slow frame.
    pub fn observe_pointer(
        &mut self,
        elapsed: f64,
        cursor: Point,
        over_head: bool,
        activity: Activity,
        size: f64,
    ) -> bool {
        let cursor = self.orbit_cursor(elapsed, size).unwrap_or(cursor);
        let reading = self.cursor.read(elapsed, cursor);
        let height = f64::from(self.pet.height_points) * size;
        let held = self.pointer_held();
        if self.drag.is_some() {
            self.swings.feed(elapsed, cursor, height);
        }
        self.read_clock(elapsed);
        let night = self.night();
        let away = self.away.unwrap_or(if night { NIGHT_AWAY } else { AWAY });
        let Some(sim) = &mut self.simulation else {
            return false;
        };
        sim.critter.set_night(night);
        let before = sim.critter.state.name();
        if activity != Activity::Free {
            self.strokes.reset();
            return false;
        }
        if reading.moved {
            sim.critter.wake();
        } else if !held && self.cursor.still_for(elapsed) >= away {
            sim.critter.fall_asleep(&sim.world);
        }
        // The first settled stand on the ground of a new day: a wave at the screen.
        if let Some(today) = self.now.map(|now| now.day)
            && self.greeted != Some(today)
            && !held
            && sim.critter.react(&sim.world, Reaction::Wave)
        {
            self.greeted = Some(today);
            self.greeting = Some(today);
        }
        if let Some((previous, seconds)) = reading.previous
            && !held
            && elapsed - self.startled_at >= STARTLE_REST
            && !sim.critter.asleep()
        {
            let middle = sim.critter.feet - Point::new(0.0, 0.5 * height);
            if attention::rushed_past(previous, cursor, seconds, middle, height)
                && (sim.critter.react(&sim.world, Reaction::Startle) || sim.critter.can_watch())
            {
                let ahead = GLANCE_AHEAD / seconds.max(1e-3);
                let gone = cursor
                    + Point::new(
                        (cursor.x - previous.x) * ahead,
                        (cursor.y - previous.y) * ahead,
                    );
                self.startled_at = elapsed;
                self.glance = Some((gone, elapsed + GLANCE_SECONDS));
            }
        }
        let over = (over_head && !held).then_some(cursor.x);
        let rubbing = self.strokes.feed(elapsed, over, height);
        match sim.critter.reaction() {
            Some((Reaction::Nuzzle, _)) if rubbing.seconds >= TICKLE_AFTER => {
                if sim.critter.react(&sim.world, Reaction::Tickle) {
                    self.strokes.reset();
                }
            }
            Some((Reaction::Nuzzle | Reaction::Tickle, _)) => {}
            _ if rubbing.rubbed => {
                sim.critter.react(&sim.world, Reaction::Nuzzle);
            }
            _ => {}
        }
        sim.critter.state.name() != before
    }

    /// The head turn to follow now: toward the cursor while it moves near a pet at rest,
    /// or toward where a cursor rushing past went.
    fn gaze_target(&mut self, elapsed: f64, size: f64) -> Option<(f32, f32)> {
        let sim = self.simulation.as_ref()?;
        if self.pointer_held() {
            return None;
        }
        let critter = sim.critter;
        let height = f64::from(self.pet.height_points) * size;
        let lift = if critter.seated() {
            HEAD_SITTING
        } else {
            HEAD_STANDING
        };
        let head = critter.feet - Point::new(0.0, lift * height);
        if let Some(window) = critter.noticing() {
            self.glance = None;
            return Some(attention::look_angles(head, window, self.yaw, height));
        }
        if let Some((point, until)) = self.glance {
            let glancing = match critter.reaction() {
                Some((Reaction::Startle, time)) => time >= STARTLE_GLANCE,
                Some(_) => false,
                None => critter.can_watch(),
            };
            if elapsed >= until || (!glancing && critter.reaction().is_none()) {
                self.glance = None;
            } else if glancing {
                return Some(attention::look_angles(head, point, self.yaw, height));
            }
        }
        if !critter.can_watch() || self.cursor.still_for(elapsed) >= LOOK_LINGER {
            return None;
        }
        let cursor = self.cursor.last()?;
        let away = cursor - critter.feet;
        (away.x.hypot(away.y) <= LOOK_RANGE * height)
            .then(|| attention::look_angles(head, cursor, self.yaw, height))
    }

    /// Whether the pointer may hit, press or drag the pet: false in click-through.
    pub fn takes_pointer(&self) -> bool {
        !self.click_through
    }

    /// Watch only. Turning it on drops a press without a poke and a drag without a
    /// throw; the pet keeps its behavior and props. Returns whether it changed.
    pub fn set_click_through(&mut self, on: bool) -> bool {
        if self.click_through == on {
            return false;
        }
        self.click_through = on;
        if on {
            self.press = None;
            if self.drag.take().is_some()
                && let Some(sim) = &mut self.simulation
            {
                sim.critter.relocate(&sim.world, sim.critter.feet, false);
            }
        }
        true
    }

    /// Where the first window is centered: on the whole diagnostic track, or on the pet.
    pub fn focus(&self) -> Point {
        if matches!(self.mode, Mode::Walk(_)) {
            self.track.center
        } else {
            self.center
        }
    }

    /// Advances behavior and animation to `elapsed` seconds. `cursor` is given
    /// while dragging or following. Returns whether the pose is now held, as
    /// after a rest animation finishes, so the frame on screen can stay.
    pub fn step(
        &mut self,
        now: Instant,
        elapsed: f64,
        cursor: Option<Point>,
        activity: Activity,
        size: f64,
    ) -> bool {
        if let Some(cursor) = cursor {
            self.pointer_moved(cursor);
        }
        let pressed = self.pointer_held();
        let (demo, preview) = if matches!(self.mode, Mode::Demo | Mode::Scenes) {
            let length = if previews(&self.pet).next().is_some() || self.mode == Mode::Scenes {
                preview_length(&self.pet)
            } else {
                0.0
            };
            let local = elapsed.rem_euclid(self.demo_cycle + length);
            if local < self.demo_cycle {
                (Some(demo_action(&self.pet, local)), None)
            } else {
                (None, preview_scene(&self.pet, local - self.demo_cycle))
            }
        } else {
            (None, None)
        };
        self.preview = preview.map(|(kind, _)| kind);
        self.skipped_preview = self
            .preview
            .filter(|kind| pressed || self.skipped_preview == Some(*kind));
        self.demo_scene = None;
        let kind = demo.and_then(|(_, phase)| phase.map(|phase| phase.kind));
        self.skipped_demo_prop =
            kind.filter(|kind| pressed || self.skipped_demo_prop == Some(*kind));
        self.demo_prop_phase = None;
        let mut stopped_walking = None;
        let action = if let Some(sim) = &mut self.simulation {
            let was_walking = matches!(sim.critter.state, State::Walk { .. });
            let input = if let (Some(drag), Some(cursor)) = (&mut self.drag, cursor) {
                drag.sample(now, cursor);
                Input::Hold(cursor - drag.offset)
            } else if pressed {
                Input::Pressed
            } else {
                Input::Free
            };
            sim.advance(elapsed, input, activity, cursor.unwrap_or_default());
            if was_walking && matches!(sim.critter.state, State::Peek { .. }) {
                // Settle from the last step instead of playing another step while stationary.
                stopped_walking = Some(elapsed);
            }
            self.center = render_center(sim.rendered_feet(elapsed), size, self.pet.height_points);
            let target = sim.facing_yaw(&self.pet);
            let turn = (elapsed - self.pose_time).min(0.1) as f32 * 10.0;
            self.yaw += (target - self.yaw).clamp(-turn, turn);
            self.pet.critter_action(sim.critter)
        } else if let (Some(drag), Some(cursor)) = (&self.drag, cursor) {
            self.center = cursor - drag.offset;
            self.pet.action("dangle", true)
        } else {
            match self.mode {
                Mode::Walk(speed) => {
                    self.center = self.track.position(elapsed * f64::from(speed));
                    self.pet.action("walk", true)
                }
                Mode::Demo | Mode::Scenes => {
                    let action = if let Some((kind, time)) = preview
                        && self.skipped_preview.is_none()
                    {
                        let height = f64::from(self.pet.height_points) * size;
                        let cue = match kind {
                            Preview::Rain => {
                                let cue = scene::rain_cue(time, 1.0);
                                self.yaw = scene::rain_yaw(time, 1.0, self.pet.walk_yaw);
                                self.center = self.track.center
                                    + Point::new(
                                        (cue.offset - scene::RAIN_TRAVEL * 0.5) * height,
                                        0.0,
                                    );
                                self.demo_prop_phase = Some(PropPhase {
                                    kind: PropKind::Umbrella,
                                    elapsed: time,
                                });
                                cue
                            }
                            Preview::Door => {
                                let cue = scene::door_cue(time);
                                let side = if time < scene::DOOR_TRANSFER {
                                    -1.0
                                } else {
                                    1.0
                                };
                                self.center = self.track.center
                                    + Point::new(
                                        (side * 1.25 + cue.offset) * height,
                                        side * -0.25 * height,
                                    );
                                self.yaw = 0.52;
                                cue
                            }
                            Preview::Butterfly => {
                                let cue = scene::butterfly_cue(time, 1.0);
                                self.yaw = scene::butterfly_yaw(time, 1.0, self.pet.walk_yaw);
                                self.center = self.track.center
                                    + Point::new(
                                        (cue.offset - scene::BUTTERFLY_TRAVEL * 0.5) * height,
                                        0.0,
                                    );
                                cue
                            }
                            Preview::Doze => {
                                let breath =
                                    self.pet.body.lie_sleep.map_or(1.0, |sleep| sleep.breath);
                                self.center = self.track.center;
                                self.yaw = 1.0;
                                Cue {
                                    action: "sleep-lie",
                                    animation_time: time.rem_euclid(breath),
                                    visible: true,
                                    art: Some(SceneArt::Doze {
                                        elapsed: time as f32,
                                        facing: 1.0,
                                    }),
                                    offset: 0.0,
                                }
                            }
                            Preview::Dizzy => {
                                let length = self.pet.body.reactions[Reaction::Dizzy as usize]
                                    .unwrap_or(1.0);
                                self.center = self.track.center;
                                self.yaw = behavior::dizzy_yaw(time, length);
                                Cue {
                                    action: "dizzy",
                                    animation_time: time,
                                    visible: true,
                                    art: Some(SceneArt::Stars {
                                        elapsed: time as f32,
                                    }),
                                    offset: 0.0,
                                }
                            }
                        };
                        self.demo_scene = Some(cue);
                        self.pet.action(cue.action, false)
                    } else if let Some((action, phase)) = demo
                        && self.skipped_demo_prop.is_none()
                    {
                        self.center = self.track.center;
                        self.yaw = PREVIEW_YAW;
                        self.demo_prop_phase = phase;
                        action
                    } else {
                        self.pet.action("idle", true)
                    };
                    let downpour = matches!(self.demo_scene.and_then(|cue| cue.art), Some(SceneArt::Rain { elapsed, .. })
                        if (scene::RAIN_DRENCH as f32..scene::RAIN_CLEAR as f32).contains(&elapsed));
                    if downpour && !self.downpour {
                        println!("scene=rain-downpour elapsed={elapsed:.3}");
                    }
                    self.downpour = downpour;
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
        let target = self.gaze_target(elapsed, size);
        self.gaze.step(target, elapsed - self.pose_time);
        self.animator.set_look(self.gaze.turn());
        let freeze = (self.simulation.as_ref().is_some_and(|sim| {
            sim.holds_pose(elapsed, f64::from(self.pet.rig.clips[action.clip].duration))
        }) || (self.mode == Mode::Still && self.drag.is_none()))
            && !self.gaze.active();
        let held = if self.drag.is_some() || !freeze {
            self.still_pose_time.take()
        } else {
            None
        };
        if let Some(sim) = &self.simulation
            && matches!(sim.critter.state, State::Seated(_))
        {
            self.animator
                .select_held(action, self.pet.body.sit_seconds, elapsed);
        } else {
            self.animator
                .select(&self.pet.rig, action, elapsed, held.or(stopped_walking));
            let phase = self
                .simulation
                .as_ref()
                .and_then(Simulation::animation_phase)
                .or_else(|| self.demo_scene.map(|cue| (cue.animation_time, 0.0)))
                .or_else(|| self.demo_prop_phase.map(|phase| (phase.elapsed, 1.0)));
            if let Some((phase, rate)) = phase {
                self.animator.set_phase(phase, rate, elapsed);
            } else {
                self.animator.set_rate(
                    self.simulation
                        .as_ref()
                        .map_or(1.0, |sim| sim.playback_rate(size)),
                    elapsed,
                );
            }
        }
        self.pose_time = elapsed;
        freeze
    }

    /// The frame tier for the state `step` last produced.
    pub fn frame_rate(&self, refresh_hz: u32, held: bool) -> u32 {
        let moving = self.pointer_held()
            || self.animator.is_fading()
            || self
                .simulation
                .as_ref()
                .is_some_and(|sim| sim.critter.state.animated_at_refresh_rate());
        self.mode
            .frame_rate(refresh_hz, moving, held || self.dozing())
    }

    /// Sound asleep and not watching anything: the breath and the "Z z" step at the held
    /// rate, and every one of those frames is drawn.
    pub fn dozing(&self) -> bool {
        !self.gaze.active()
            && self
                .simulation
                .as_ref()
                .is_some_and(|sim| sim.critter.dozing())
    }

    /// One-shot clip time in seconds, or no prop when the action is inactive.
    pub fn prop_phase(&self) -> Option<PropPhase> {
        self.simulation
            .as_ref()
            .and_then(|sim| sim.critter.prop_phase())
            .or(self.demo_prop_phase)
    }

    fn scene_cue(&self) -> Option<Cue> {
        self.simulation
            .as_ref()
            .and_then(|sim| sim.critter.scene_cue())
            .or(self.demo_scene)
    }

    pub fn scene_art(&self) -> Option<SceneArt> {
        self.scene_cue().and_then(|cue| cue.art).or_else(|| {
            self.simulation
                .as_ref()
                .and_then(|sim| sim.critter.effect())
                .or_else(|| {
                    // The demo blows its bubbles too.
                    self.demo_prop_phase
                        .filter(|phase| phase.kind == PropKind::Bubbles)
                        .map(|phase| SceneArt::Bubbles {
                            elapsed: phase.elapsed as f32,
                            facing: 1.0,
                        })
                })
        })
    }

    pub fn body_visible(&self) -> bool {
        self.scene_cue().is_none_or(|cue| cue.visible)
    }

    /// Keep the scene inside the same viewport by recentering sooner, only while it plays.
    pub fn view_margin(&self, size: f64) -> Point {
        let height = f64::from(self.pet.height_points) * size;
        let normal = edge_margin(self.pet.height_points, size);
        match self.scene_art() {
            Some(SceneArt::Rain { .. }) => Point::new(1.04 * height, 1.09 * height),
            Some(SceneArt::Door { .. }) => Point::new(0.99 * height, 0.68 * height),
            Some(SceneArt::Butterfly { .. }) => Point::new(1.04 * height, 1.09 * height),
            Some(SceneArt::Bubbles { .. }) => Point::new(1.0 * height, 1.05 * height),
            Some(SceneArt::Doze { .. } | SceneArt::Stars { .. }) | None => normal,
        }
    }

    pub fn cancel_prop(&mut self) {
        if let Some(sim) = &mut self.simulation {
            sim.critter.cancel_prop();
        }
        if let Some(phase) = self.demo_prop_phase.take()
            && self.preview.is_none()
        {
            self.skipped_demo_prop = Some(phase.kind);
        }
        self.demo_scene = None;
        self.skipped_preview = self.preview;
    }

    pub fn set_prop_view(&mut self, origin: Point) {
        if let Some(sim) = &mut self.simulation {
            sim.world.prop_view = Some((Rect::from_origin_size(origin, self.viewport), self.yaw));
        }
    }

    pub fn pointer_held(&self) -> bool {
        self.press.is_some() || self.drag.is_some()
    }

    /// The caller has already hit-tested the press. Leave the pet in place until it is dragged.
    pub fn pointer_down(&mut self, now: Instant, cursor: Point) -> bool {
        if self.pointer_held() || self.click_through || !self.body_visible() {
            return false;
        }
        self.press = Some(Press { at: now, cursor });
        self.strokes.reset();
        self.cancel_prop();
        true
    }

    pub fn pointer_moved(&mut self, cursor: Point) {
        let Some(press) = self.press else {
            return;
        };
        let delta = cursor - press.cursor;
        if delta.x.hypot(delta.y) < DRAG_DISTANCE {
            return;
        }
        let anchor = if let Some(sim) = &self.simulation {
            sim.critter.feet
        } else {
            self.mode = Mode::Still;
            self.center
        };
        self.drag = Some(Drag {
            offset: press.cursor - anchor,
            samples: VecDeque::from([(press.at, press.cursor)]),
        });
        self.swings = Swings::default();
        self.press = None;
    }

    /// A brief press pokes the pet; a drag throws it with the pointer's recent velocity.
    pub fn release(
        &mut self,
        now: Instant,
        elapsed: f64,
        cursor: Point,
        activity: Activity,
    ) -> bool {
        self.pointer_moved(cursor);
        if let Some(press) = self.press.take() {
            if now - press.at <= POKE_TIME
                && let Some(sim) = &mut self.simulation
            {
                sim.advance(elapsed, Input::Poke(cursor.x), activity, cursor);
            }
            return true;
        }
        let Some(mut drag) = self.drag.take() else {
            return false;
        };
        if let Some(sim) = &mut self.simulation {
            drag.sample(now, cursor);
            sim.advance(
                elapsed,
                Input::Release {
                    feet: cursor - drag.offset,
                    velocity: drag.velocity(now, cursor),
                },
                activity,
                cursor,
            );
            if std::mem::take(&mut self.swings).shaken() && activity == Activity::Free {
                sim.critter.shaken();
            }
        } else {
            self.center = cursor - drag.offset;
        }
        true
    }

    /// Cancels a press or drag without a poke or throw, as when the overlay hides.
    pub fn cancel_pointer(&mut self) {
        self.cancel_prop();
        self.press = None;
        self.strokes.reset();
        self.swings = Swings::default();
        self.glance = None;
        let was_dragging = self.drag.take().is_some();
        if let Some(sim) = &mut self.simulation {
            sim.critter.cancel_look();
            sim.critter.cancel_peek();
            if was_dragging {
                sim.critter.relocate(&sim.world, sim.critter.feet, false);
            }
        }
    }

    /// Fits the pet to the usable area of a display. `feet` moves a simulated
    /// pet there; `recover` re-seats it even if it is still inside the bounds.
    pub fn place(
        &mut self,
        screen: Rect,
        windows: &[Window],
        size: f64,
        feet: Option<Point>,
        recover: bool,
    ) {
        self.track = make_track(screen);
        self.viewport = viewport_size(self.mode, &self.track, size, self.pet.height_points);
        if let Some(sim) = &mut self.simulation {
            let grounded = sim.critter.support() == Some(GROUND);
            sim.update_world(screen, windows, size);
            if recover
                || feet.is_some()
                || sim.world.bounds.clamp(sim.critter.feet) != sim.critter.feet
            {
                sim.critter
                    .relocate(&sim.world, feet.unwrap_or(sim.critter.feet), grounded);
            }
            self.center = render_center(
                sim.rendered_feet(self.pose_time),
                size,
                self.pet.height_points,
            );
        } else {
            let margin = edge_margin(self.pet.height_points, size);
            let dx = margin.x.min((screen.right - screen.left) * 0.5);
            let dy = margin.y.min((screen.bottom - screen.top) * 0.5);
            self.center = Rect {
                left: screen.left + dx,
                right: screen.right - dx,
                top: screen.top + dy,
                bottom: screen.bottom - dy,
            }
            .clamp(self.center);
        }
    }

    /// The neighboring display a pet steps onto once it has walked to the
    /// ground edge it faces, with the x coordinate where it enters. `screens`,
    /// `clearance` and `cursor` share one unit; a cursor limits the choice to
    /// the display it is on.
    pub fn walk_off(
        &self,
        screens: &[Rect],
        screen: usize,
        clearance: f64,
        cursor: Option<Point>,
        activity: Activity,
    ) -> Option<(usize, f64)> {
        let sim = self.simulation.as_ref()?;
        if self.pointer_held()
            || sim.critter.support() != Some(GROUND)
            || matches!(
                sim.critter.state,
                State::Poke(_)
                    | State::Look(_)
                    | State::Rain { .. }
                    | State::Butterfly { .. }
                    | State::React { .. }
                    | State::Sleep { .. }
                    | State::Wake { .. }
                    | State::Notice { .. }
            )
            || activity == Activity::Stay
        {
            return None;
        }
        let direction = f64::from(sim.critter.facing);
        let edge = if direction > 0.0 {
            sim.world.bounds.right
        } else {
            sim.world.bounds.left
        };
        if (sim.critter.feet.x - edge).abs() >= 0.01 {
            return None;
        }
        let index = neighbor(screens, screen, direction, clearance)?;
        if cursor.is_some_and(|point| screen_at(screens, point) != Some(index)) {
            return None;
        }
        let next = screens[index];
        Some((
            index,
            if direction > 0.0 {
                next.left
            } else {
                next.right
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Asset;

    const SCREEN: Rect = Rect {
        left: 0.0,
        top: 0.0,
        right: 1920.0,
        bottom: 1080.0,
    };
    const NEXT_SCREEN: Rect = Rect {
        left: 1920.0,
        top: 0.0,
        right: 3840.0,
        bottom: 1080.0,
    };

    fn actor(mode: Mode) -> Actor {
        let options = Options {
            mode,
            seed: Some(42),
            ..Options::default()
        };
        Actor::new(Asset::load(None).unwrap().pet, &options, SCREEN, 1.0)
    }

    fn feet(actor: &Actor) -> Point {
        actor.simulation.as_ref().unwrap().critter.feet
    }

    fn state(actor: &Actor) -> State {
        actor.simulation.as_ref().unwrap().critter.state
    }

    #[test]
    fn diagnostic_walk_follows_the_track_at_the_display_rate() {
        let mut actor = actor(Mode::Walk(200));
        assert_eq!(actor.focus(), actor.track.center);
        assert_eq!(actor.center, actor.track.position(0.0));
        let held = actor.step(Instant::now(), 1.5, None, Activity::Free, 1.0);
        assert!(!held);
        assert_eq!(actor.center, actor.track.position(300.0));
        assert_eq!(actor.pose_time, 1.5);
        assert_eq!(actor.frame_rate(120, held), 60);
    }

    #[test]
    fn still_preview_holds_until_dragged_and_stays_where_dropped() {
        let mut actor = actor(Mode::Still);
        let now = Instant::now();
        let start = actor.center;
        assert!(actor.step(now, 0.1, None, Activity::Free, 1.0));
        assert_eq!(actor.frame_rate(60, true), 10);

        let grip = start + Point::new(4.0, -6.0);
        assert!(actor.pointer_down(now, grip));
        let cursor = grip + Point::new(30.0, 12.0);
        assert!(!actor.step(now, 0.3, Some(cursor), Activity::Free, 1.0));
        assert_eq!(actor.center, start + Point::new(30.0, 12.0));
        assert_eq!(actor.frame_rate(60, false), 60);

        let drop = cursor + Point::new(5.0, 5.0);
        assert!(actor.release(now, 0.4, drop, Activity::Free));
        assert!(!actor.release(now, 0.4, drop, Activity::Free));
        assert_eq!(actor.center, start + Point::new(35.0, 17.0));
        assert!(actor.step(now, 0.5, None, Activity::Free, 1.0));
    }

    fn start_cola(actor: &mut Actor) {
        let critter = &mut actor.simulation.as_mut().unwrap().critter;
        critter.state = State::Prop {
            phase: PropPhase {
                kind: PropKind::Cola,
                elapsed: 0.0,
            },
            rest: crate::behavior::PropRest::Idle(4.5),
        };
    }

    #[test]
    fn prop_phase_tracks_the_one_shot_and_returns_to_the_idle_frame_tier() {
        let mut actor = actor(Mode::Desktop);
        let now = Instant::now();
        let start = feet(&actor);
        start_cola(&mut actor);
        assert!(!actor.step(now, 0.25, None, Activity::Free, 1.0));
        assert_eq!(actor.prop_phase().map(|phase| phase.elapsed), Some(0.25));
        assert_eq!(actor.frame_rate(144, false), 60);
        assert_eq!(feet(&actor), start);

        // The old 3.1-second clip would already be over; now the can is still visible.
        assert!(!actor.step(now, 4.0, None, Activity::Free, 1.0));
        assert_ne!(
            actor.pet.draw_ranges(actor.prop_phase()),
            actor.pet.draw_ranges(None)
        );
        assert_eq!(actor.frame_rate(144, false), 60);
        let end = actor.pet.body.props[PropKind::Cola as usize]
            .unwrap()
            .seconds;
        assert!(!actor.step(now, end, None, Activity::Free, 1.0));
        assert!(matches!(state(&actor), State::Idle(4.5)));
        assert!(actor.prop_phase().is_none());
        actor.step(now, end + 0.25, None, Activity::Free, 1.0);
        actor.animator.sample(&actor.pet.rig, end + 0.25);
        assert_eq!(actor.frame_rate(144, false), 30);
    }

    #[test]
    fn pressing_cancels_cola_immediately_but_release_can_still_poke_or_throw() {
        let mut actor = actor(Mode::Desktop);
        let now = Instant::now();
        let grip = feet(&actor);
        start_cola(&mut actor);
        assert!(actor.pointer_down(now, grip));
        assert!(actor.pointer_held());
        assert!(actor.drag.is_none());
        assert!(actor.prop_phase().is_none());
        assert!(matches!(state(&actor), State::Idle(4.5)));
        actor.step(now, 0.04, Some(grip), Activity::Free, 1.0);
        assert!(actor.prop_phase().is_none());
        assert!(actor.release(now + Duration::from_millis(80), 0.08, grip, Activity::Free));
        assert!(matches!(state(&actor), State::Poke(_)));

        start_cola(&mut actor);
        let now = now + Duration::from_secs(1);
        assert!(actor.pointer_down(now, grip));
        let lifted = grip + Point::new(16.0, -40.0);
        let next = now + Duration::from_millis(50);
        actor.step(next, 1.05, Some(lifted), Activity::Free, 1.0);
        assert!(matches!(state(&actor), State::Held));
        assert!(actor.release(next, 1.05, lifted, Activity::Free));
        assert!(matches!(state(&actor), State::Fall(v) if v.y < 0.0));
        assert!(actor.prop_phase().is_none());
    }

    #[test]
    fn lifecycle_cancellation_discards_cola_without_resuming_it() {
        let mut actor = actor(Mode::Desktop);
        let now = Instant::now();
        start_cola(&mut actor);
        actor.cancel_pointer(); // Shared pause/hide path on both platforms.
        assert!(actor.prop_phase().is_none());
        actor.step(now, 0.1, None, Activity::Free, 1.0);
        assert!(matches!(state(&actor), State::Idle(_)));

        start_cola(&mut actor);
        actor.place(NEXT_SCREEN, &[], 1.0, None, false);
        assert!(actor.prop_phase().is_none());
        actor.step(now, 0.2, None, Activity::Free, 1.0);
        assert!(matches!(state(&actor), State::Idle(_)));
    }

    #[test]
    fn a_finished_fan_holds_the_final_sit_pose_on_the_first_frame() {
        let mut actor = actor(Mode::Desktop);
        let now = Instant::now();
        let critter = &mut actor.simulation.as_mut().unwrap().critter;
        critter.body.props[PropKind::Fan as usize] = Some(crate::prop::PropMotion {
            seconds: 2.7,
            ..Default::default()
        });
        critter.state = State::Prop {
            phase: PropPhase {
                kind: PropKind::Fan,
                elapsed: 0.0,
            },
            rest: crate::behavior::PropRest::Sit(4.5),
        };
        assert!(!actor.step(now, 0.2, None, Activity::Free, 1.0));
        assert_eq!(actor.frame_rate(144, false), 60);
        let held = actor.step(now, 2.81, None, Activity::Free, 1.0);
        assert!(held, "completed fan replayed the sitting entry");
        assert!(matches!(state(&actor), State::Seated(4.5)));
        assert_eq!(actor.frame_rate(144, held), crate::motion::HELD_RATE);
        let sit = actor.pet.action("sit", false);
        let mut expected = Animator::new(&actor.pet.rig, sit);
        assert_eq!(
            actor.animator.sample(&actor.pet.rig, 2.81),
            expected.sample(&actor.pet.rig, actor.pet.body.sit_seconds)
        );
    }

    #[test]
    fn lifecycle_cancellation_ends_the_peek_and_restores_the_idle_frame_tier() {
        use crate::world::{Edge, SurfaceId};

        let mut actor = actor(Mode::Pet);
        let now = Instant::now();
        let rect = Rect::from_origin_size(Point::new(450.0, 400.0), Point::new(500.0, 600.0));
        let sim = actor.simulation.as_mut().unwrap();
        // Peek at the corner rather than hang from it.
        sim.critter.body.hang_seconds = None;
        sim.update_world(SCREEN, &[Window { id: 7, rect }], 1.0);
        let x = rect.left + sim.critter.body.length;
        let on_top = SurfaceId {
            window: Some(7),
            edge: Edge::Top,
        };
        sim.critter
            .relocate(&sim.world, Point::new(x, rect.top - 10.0), false);
        sim.advance(0.1, Input::Free, Activity::Free, Point::default());
        sim.advance(0.2, Input::Free, Activity::Free, Point::default());
        assert_eq!(sim.critter.support(), Some(on_top));
        sim.critter.state = State::Walk {
            target: x,
            wall: Some(SurfaceId {
                edge: Edge::Left,
                ..on_top
            }),
        };
        assert!(!actor.step(now, 0.2, None, Activity::Free, 1.0));
        assert!(matches!(state(&actor), State::Peek { .. }));
        assert_eq!(actor.frame_rate(144, false), 60);
        let start = feet(&actor);

        actor.cancel_pointer(); // Shared pause/hide path on both platforms.
        assert!(matches!(state(&actor), State::Idle(_)));
        for frame in 13..=44 {
            let elapsed = f64::from(frame) / 60.0;
            actor.step(now, elapsed, None, Activity::Free, 1.0);
            actor.animator.sample(&actor.pet.rig, elapsed);
            assert!(matches!(state(&actor), State::Idle(_)));
            assert_eq!(feet(&actor), start);
        }
        assert_eq!(actor.frame_rate(144, false), 30);
    }

    #[test]
    fn click_through_drops_a_press_or_drag_without_poking_or_throwing() {
        let mut actor = actor(Mode::Desktop);
        let now = Instant::now();
        assert!(actor.takes_pointer());
        let grip = feet(&actor);
        assert!(actor.pointer_down(now, grip));
        assert!(actor.set_click_through(true));
        assert!(!actor.set_click_through(true));
        assert!(!actor.takes_pointer() && !actor.pointer_held());
        // Releasing the old press is not a poke, and a new press is refused.
        assert!(!actor.release(now + Duration::from_millis(80), 0.08, grip, Activity::Free));
        assert!(matches!(state(&actor), State::Idle(_)));
        assert!(!actor.pointer_down(now, grip));
        assert!(!actor.pointer_held());
        assert!(actor.set_click_through(false));

        // A drag in progress lets the pet drop straight down from the grip.
        let next = now + Duration::from_secs(1);
        assert!(actor.pointer_down(next, grip));
        let lifted = grip + Point::new(-60.0, -200.0);
        actor.step(next, 1.05, Some(lifted), Activity::Free, 1.0);
        assert!(matches!(state(&actor), State::Held));
        assert!(actor.set_click_through(true));
        assert!(!actor.pointer_held());
        assert!(matches!(state(&actor), State::Fall(v) if v == Point::default()));
        assert_eq!(feet(&actor), lifted);
        let moved = lifted + Point::new(300.0, 0.0);
        assert!(!actor.release(
            next + Duration::from_millis(40),
            1.09,
            moved,
            Activity::Free
        ));
        actor.step(next, 1.1, Some(moved), Activity::Free, 1.0);
        assert!(matches!(state(&actor), State::Fall(_)));
        assert_eq!(feet(&actor).x, lifted.x);

        // Turning it back off takes only new gestures.
        assert!(actor.set_click_through(false));
        assert!(actor.takes_pointer() && !actor.pointer_held());
        assert!(actor.pointer_down(next, feet(&actor)));
    }

    #[test]
    fn click_through_leaves_a_playing_prop_and_its_frame_tier_alone() {
        let mut actor = actor(Mode::Desktop);
        let now = Instant::now();
        start_cola(&mut actor);
        assert!(!actor.step(now, 0.25, None, Activity::Free, 1.0));
        assert!(actor.set_click_through(true));
        assert!(!actor.step(now, 0.5, None, Activity::Free, 1.0));
        assert_eq!(actor.prop_phase().map(|phase| phase.elapsed), Some(0.5));
        assert_eq!(actor.frame_rate(144, false), 60);
        let end = actor.pet.body.props[PropKind::Cola as usize]
            .unwrap()
            .seconds;
        assert!(!actor.step(now, end, None, Activity::Free, 1.0));
        assert!(matches!(state(&actor), State::Idle(4.5)));
    }

    /// A pet settled on a window top, and the window.
    fn perched(actor: &mut Actor) -> Window {
        let window = Window {
            id: 7,
            rect: Rect::from_origin_size(Point::new(450.0, 400.0), Point::new(500.0, 600.0)),
        };
        let sim = actor.simulation.as_mut().unwrap();
        sim.update_world(SCREEN, &[window], 1.0);
        sim.critter
            .relocate(&sim.world, Point::new(700.0, window.rect.top - 10.0), false);
        for frame in 1..=60 {
            sim.advance(
                f64::from(frame) / 60.0,
                Input::Free,
                Activity::Free,
                Point::default(),
            );
        }
        assert_eq!(sim.critter.support().and_then(|id| id.window), Some(7));
        sim.critter.settle(6.0);
        window
    }

    #[test]
    fn a_ride_holds_at_the_display_rate_until_the_window_settles() {
        let mut actor = actor(Mode::Pet);
        let now = Instant::now();
        let mut window = perched(&mut actor);
        let ride = actor.pet.body.ride.unwrap();
        let mut elapsed = 1.0;
        for frame in 0..90 {
            elapsed += 1.0 / 60.0;
            window.rect.left += 2.0;
            window.rect.right += 2.0;
            actor
                .simulation
                .as_mut()
                .unwrap()
                .update_world(SCREEN, &[window], 1.0);
            assert!(!actor.step(now, elapsed, None, Activity::Free, 1.0));
            assert!(matches!(state(&actor), State::Ride { .. }), "frame {frame}");
            assert_eq!(actor.frame_rate(144, false), 60);
            if frame > 45 {
                let sim = actor.simulation.as_ref().unwrap();
                assert_eq!(sim.animation_phase(), Some((ride.hold, 0.0)));
            }
        }
        let stopped = elapsed;
        let expected = crate::behavior::RIDE_SETTLE + ride.seconds - ride.hold;
        while matches!(state(&actor), State::Ride { .. }) {
            elapsed += 1.0 / 60.0;
            actor.step(now, elapsed, None, Activity::Free, 1.0);
            actor.animator.sample(&actor.pet.rig, elapsed);
            assert!(elapsed - stopped < expected + 2.0 / 60.0);
        }
        assert!((elapsed - stopped - expected).abs() < 2.0 / 60.0);
        assert!(matches!(state(&actor), State::Idle(6.0)));
        for _ in 0..15 {
            elapsed += 1.0 / 60.0;
            actor.step(now, elapsed, None, Activity::Free, 1.0);
            actor.animator.sample(&actor.pet.rig, elapsed);
        }
        assert_eq!(actor.frame_rate(144, false), 30);
    }

    #[test]
    fn stretch_and_hesitation_play_at_the_display_rate_then_fall_back() {
        let mut actor = actor(Mode::Desktop);
        let now = Instant::now();
        actor.simulation.as_mut().unwrap().critter.state = State::Stretch(0.0);
        let seconds = actor.pet.body.stretch.unwrap().seconds;
        let mut elapsed = 0.0;
        while matches!(state(&actor), State::Stretch(_)) {
            elapsed += 1.0 / 60.0;
            actor.step(now, elapsed, None, Activity::Free, 1.0);
            let sim = actor.simulation.as_ref().unwrap();
            if let State::Stretch(phase) = sim.critter.state {
                assert_eq!(actor.frame_rate(144, false), 60);
                assert_eq!(sim.animation_phase(), Some((phase, 1.0)));
            }
            assert!(elapsed < seconds + 0.1);
        }
        assert!(matches!(state(&actor), State::Idle(_)));
        for _ in 0..15 {
            elapsed += 1.0 / 60.0;
            actor.step(now, elapsed, None, Activity::Free, 1.0);
            actor.animator.sample(&actor.pet.rig, elapsed);
        }
        assert_eq!(actor.frame_rate(144, false), 30);
        // Paused mid-hesitation, the pet stays and never resumes the jump.
        let mut actor = actor_with_hesitation();
        actor.cancel_pointer();
        assert!(matches!(state(&actor), State::Idle(_)));
    }

    fn actor_with_hesitation() -> Actor {
        let mut actor = actor(Mode::Pet);
        let window = perched(&mut actor);
        let sim = actor.simulation.as_mut().unwrap();
        let leap = crate::behavior::Leap {
            target: crate::world::SurfaceId {
                window: Some(window.id),
                edge: crate::world::Edge::Top,
            },
            origin: Point::new(window.rect.left, window.rect.top),
            to: sim.critter.feet,
        };
        sim.critter.state = State::Hesitate {
            remaining: 0.5,
            leap,
        };
        actor
    }

    #[test]
    fn a_short_press_pokes_once_without_moving_the_feet() {
        let mut actor = actor(Mode::Desktop);
        let now = Instant::now();
        let start = feet(&actor);
        let grip = start + Point::new(-12.0, -70.0);
        assert!(actor.pointer_down(now, grip));
        assert!(actor.drag.is_none() && actor.pointer_held());
        assert!(actor.release(
            now + Duration::from_millis(80),
            0.08,
            grip + Point::new(2.0, 0.0),
            Activity::Stay,
        ));
        assert!(!actor.pointer_held());
        assert!(matches!(state(&actor), State::Poke(_)));
        assert_eq!(actor.simulation.as_ref().unwrap().critter.facing, -1.0);
        for frame in 5..90 {
            let t = f64::from(frame) / 60.0;
            actor.step(now, t, None, Activity::Stay, 1.0);
            actor.animator.sample(&actor.pet.rig, t);
            assert_eq!(feet(&actor), start);
            if frame == 11 {
                // Six 60 Hz frames after selecting the clip, its recoil is no longer blended away.
                assert!(matches!(state(&actor), State::Poke(_)));
                assert!(!actor.animator.is_fading());
            }
        }
        assert!(matches!(state(&actor), State::Sit(_)));
    }

    #[test]
    fn long_and_cancelled_presses_do_not_poke() {
        let mut actor = actor(Mode::Desktop);
        let now = Instant::now();
        let grip = feet(&actor);
        assert!(actor.pointer_down(now, grip));
        assert!(actor.release(now + POKE_TIME, 0.25, grip, Activity::Free));
        assert!(matches!(state(&actor), State::Poke(_)));
        actor.simulation.as_mut().unwrap().critter.state = State::Idle(5.0);

        let next = now + Duration::from_secs(1);
        assert!(actor.pointer_down(next, grip));
        assert!(actor.release(
            next + POKE_TIME + Duration::from_millis(1),
            1.3,
            grip,
            Activity::Free
        ));
        assert!(matches!(state(&actor), State::Idle(_)));

        assert!(actor.pointer_down(next, grip));
        actor.cancel_pointer();
        assert!(!actor.release(next, 1.4, grip, Activity::Free));
        assert!(matches!(state(&actor), State::Idle(_)));
    }

    #[test]
    fn movement_latches_the_drag_even_if_the_pointer_returns_to_the_press() {
        let mut actor = actor(Mode::Desktop);
        let now = Instant::now();
        let grip = feet(&actor);
        let moved = grip + Point::new(DRAG_DISTANCE, 0.0);
        for release in [grip, moved] {
            assert!(actor.pointer_down(now, grip));
            if release == grip {
                actor.pointer_moved(moved);
            }
            assert!(actor.release(
                now + Duration::from_millis(50),
                0.05,
                release,
                Activity::Free
            ));
            assert!(matches!(state(&actor), State::Fall(_)));
        }
    }

    #[test]
    fn simulated_pet_follows_the_grip_then_is_thrown_and_lands() {
        let mut actor = actor(Mode::Desktop);
        let now = Instant::now();
        let ground = feet(&actor);
        let grip = ground + Point::new(0.0, -70.0);
        assert!(actor.pointer_down(now, grip));
        assert!(matches!(state(&actor), State::Idle(_)));

        let lifted = grip + Point::new(-40.0, -300.0);
        actor.step(
            now + Duration::from_millis(200),
            0.2,
            Some(lifted),
            Activity::Free,
            1.0,
        );
        assert!(matches!(state(&actor), State::Held));
        assert_eq!(feet(&actor), ground + Point::new(-40.0, -300.0));
        assert_eq!(
            actor.center,
            render_center(feet(&actor), 1.0, actor.pet.height_points)
        );

        let thrown = lifted + Point::new(30.0, 0.0);
        assert!(actor.release(
            now + Duration::from_millis(250),
            0.25,
            thrown,
            Activity::Free
        ));
        let State::Fall(velocity) = state(&actor) else {
            panic!("a released pet falls");
        };
        // Only the last 50 ms of the drag count: 30 points to the right.
        assert!((velocity.x - 600.0).abs() < 1e-6 && velocity.y.abs() < 1e-6);

        let mut elapsed = 0.25;
        while !matches!(state(&actor), State::Idle(_)) {
            elapsed += 1.0 / 60.0;
            assert!(elapsed < 5.0, "the thrown pet never came to rest");
            actor.step(now, elapsed, None, Activity::Free, 1.0);
        }
        let sim = actor.simulation.as_ref().unwrap();
        assert_eq!(sim.critter.support(), Some(GROUND));
        assert_eq!(sim.critter.feet.y, sim.world.bounds.bottom);
        assert!(sim.critter.feet.x > ground.x);
    }

    #[test]
    fn staying_put_sits_at_the_animation_tier_then_holds_the_finished_pose() {
        let mut actor = actor(Mode::Desktop);
        let now = Instant::now();
        let started = 1.0 / 30.0;
        let mut elapsed = started;
        let mut held = actor.step(now, elapsed, None, Activity::Stay, 1.0);
        assert!(matches!(state(&actor), State::Sit(_)));
        let sit = actor.pet.action("sit", false);
        let duration = f64::from(actor.pet.rig.clips[sit.clip].duration);
        while !held {
            actor.animator.sample(&actor.pet.rig, elapsed);
            if elapsed - started > 0.25 {
                // Past the fade from idle, sitting down plays in place.
                assert_eq!(actor.frame_rate(60, held), 30);
            }
            elapsed += 1.0 / 30.0;
            assert!(elapsed < started + duration + 0.1, "the sit never finished");
            held = actor.step(now, elapsed, None, Activity::Stay, 1.0);
        }
        assert!(elapsed - started >= duration);
        actor.animator.sample(&actor.pet.rig, elapsed);
        assert_eq!(actor.frame_rate(60, held), 10);

        // The platform records the presented frame, then a new activity fades out of it.
        actor.still_pose_time = Some(elapsed);
        let held = actor.step(now, elapsed + 0.1, None, Activity::Free, 1.0);
        assert!(!held && actor.still_pose_time.is_none());
        assert!(matches!(state(&actor), State::Idle(_)));
        assert_eq!(actor.frame_rate(120, held), 60);
    }

    #[test]
    fn lying_down_holds_the_last_frame_then_reverses_to_get_up() {
        let mut actor = actor(Mode::Desktop);
        let sim = actor.simulation.as_mut().unwrap();
        let duration = sim.critter.body.lie_seconds.unwrap();
        sim.critter.state = State::Lie(duration + 1.0);
        let initial_feet = sim.critter.feet;
        let now = Instant::now();
        let mut saw_hold = false;
        let mut last_phase = f64::INFINITY;
        for frame in 0..((2.0 * duration + 2.0) * 60.0) as u32 {
            let elapsed = f64::from(frame) / 60.0;
            let held = actor.step(now, elapsed, None, Activity::Free, 1.0);
            actor.animator.sample(&actor.pet.rig, elapsed);
            assert_eq!(feet(&actor), initial_feet);
            if held {
                saw_hold = true;
                actor.still_pose_time = Some(elapsed);
                assert_eq!(actor.frame_rate(60, held), 10);
            }
            if matches!(state(&actor), State::Rise(_)) {
                let sim = actor.simulation.as_ref().unwrap();
                let (phase, rate) = sim.animation_phase().unwrap();
                assert!(saw_hold && !held && actor.still_pose_time.is_none());
                assert_eq!(rate, -1.0);
                assert!(phase <= duration && phase < last_phase);
                last_phase = phase;
            }
            if matches!(state(&actor), State::Idle(_)) {
                assert!(last_phase < 1.0 / 30.0);
                return;
            }
        }
        panic!("the pet did not finish getting up");
    }

    #[test]
    fn placing_on_another_display_reseats_or_drops_the_pet() {
        let mut actor = actor(Mode::Desktop);
        actor.place(NEXT_SCREEN, &[], 1.0, None, true);
        let sim = actor.simulation.as_ref().unwrap();
        assert_eq!(sim.screen, NEXT_SCREEN);
        assert_eq!(sim.critter.support(), Some(GROUND));
        assert_eq!(
            sim.critter.feet,
            Point::new(sim.world.bounds.left, NEXT_SCREEN.bottom)
        );
        assert_eq!(actor.track.center, NEXT_SCREEN.center());
        assert_eq!(
            actor.center,
            render_center(feet(&actor), 1.0, actor.pet.height_points)
        );

        // A pet dragged across keeps hanging at the grip instead of snapping to the ground.
        let now = Instant::now();
        let grip = feet(&actor);
        assert!(actor.pointer_down(now, grip));
        actor.step(
            now,
            0.0,
            Some(grip + Point::new(8.0, -10.0)),
            Activity::Free,
            1.0,
        );
        let carried = Point::new(900.0, 500.0);
        actor.place(SCREEN, &[], 1.0, Some(carried), false);
        assert_eq!(feet(&actor), carried);
        assert!(matches!(state(&actor), State::Fall(_)));

        // A larger pet needs a larger window.
        let medium = actor.viewport;
        actor.place(SCREEN, &[], 1.25, None, false);
        assert!(actor.viewport.x > medium.x && actor.viewport.y > medium.y);
    }

    #[test]
    fn previews_are_clamped_inside_the_new_display() {
        let mut actor = actor(Mode::Still);
        actor.place(NEXT_SCREEN, &[], 1.0, None, false);
        let margin = edge_margin(actor.pet.height_points, 1.0);
        assert_eq!(
            actor.center,
            Point::new(NEXT_SCREEN.left + margin.x, SCREEN.center().y)
        );
    }

    #[test]
    fn walking_off_needs_the_faced_ground_edge_and_a_neighbor() {
        let screens = [SCREEN, NEXT_SCREEN];
        let mut actor = actor(Mode::Desktop);
        let clearance = f64::from(actor.pet.height_points) + 8.0;
        let walk_off = |actor: &Actor, cursor, activity| {
            actor.walk_off(&screens, 0, clearance, cursor, activity)
        };
        assert_eq!(walk_off(&actor, None, Activity::Free), None);

        let sim = actor.simulation.as_mut().unwrap();
        sim.critter.feet.x = sim.world.bounds.right;
        sim.critter.facing = 1.0;
        assert_eq!(
            walk_off(&actor, None, Activity::Free),
            Some((1, NEXT_SCREEN.left))
        );
        assert_eq!(walk_off(&actor, None, Activity::Stay), None);
        // Following only crosses toward the display the cursor is on.
        let here = Some(SCREEN.center());
        let there = Some(NEXT_SCREEN.center());
        assert_eq!(walk_off(&actor, here, Activity::Follow), None);
        assert_eq!(
            walk_off(&actor, there, Activity::Follow),
            Some((1, NEXT_SCREEN.left))
        );

        // Facing away from the edge, or with no display beyond it, the pet turns around.
        actor.simulation.as_mut().unwrap().critter.facing = -1.0;
        assert_eq!(walk_off(&actor, None, Activity::Free), None);
        let sim = actor.simulation.as_mut().unwrap();
        sim.critter.feet.x = sim.world.bounds.left;
        assert_eq!(walk_off(&actor, None, Activity::Free), None);
        let left = Rect {
            left: -1280.0,
            right: 0.0,
            ..SCREEN
        };
        assert_eq!(
            actor.walk_off(&[SCREEN, left], 0, clearance, None, Activity::Free),
            Some((1, 0.0))
        );
    }

    // M21: the cursor readings.

    /// Polls a cursor following `path` at 30 Hz for `seconds` from `start`, stepping the
    /// actor after each reading. Returns the time after the last poll.
    fn poll(
        actor: &mut Actor,
        start: f64,
        seconds: f64,
        over_head: bool,
        path: impl Fn(f64) -> Point,
    ) -> f64 {
        let now = Instant::now();
        let mut t = start;
        for _ in 0..(seconds * 30.0).round() as u32 {
            actor.observe_pointer(t, path(t), over_head, Activity::Free, 1.0);
            let held = actor.step(now, t, None, Activity::Free, 1.0);
            actor.animator.sample(&actor.pet.rig, t);
            if held {
                actor.still_pose_time.get_or_insert(t);
            }
            t += 1.0 / 30.0;
        }
        t
    }

    fn settled(actor: &mut Actor, state: State) -> Point {
        let critter = &mut actor.simulation.as_mut().unwrap().critter;
        critter.settle(60.0);
        critter.state = state;
        critter.feet
    }

    #[test]
    fn the_head_follows_a_cursor_moving_nearby_at_the_animation_tier_then_turns_back() {
        let mut actor = actor(Mode::Desktop);
        let feet = settled(&mut actor, State::Seated(60.0));
        let far = feet + Point::new(600.0, -300.0);
        let t = poll(&mut actor, 0.0, 1.0, false, |_| far);
        assert!(!actor.gaze.active());
        assert!(actor.step(Instant::now(), t, None, Activity::Free, 1.0));
        assert_eq!(actor.frame_rate(60, true), crate::motion::HELD_RATE);

        // A slow circle about a body height from the head.
        let near = |t: f64| feet + Point::new(110.0 * t.cos(), -90.0 + 50.0 * t.sin());
        let t = poll(&mut actor, t, 2.0, false, near);
        assert!(actor.gaze.active());
        let (yaw, pitch) = actor.gaze.turn();
        assert!(yaw != 0.0 || pitch != 0.0);
        let held = actor.step(Instant::now(), t, None, Activity::Free, 1.0);
        assert!(!held);
        assert_eq!(actor.frame_rate(60, held), 30);

        // Once the cursor stops, the head turns back after three seconds and the pose holds.
        let stop = near(t);
        let t = poll(&mut actor, t, 2.5, false, |_| stop);
        assert!(actor.gaze.active());
        let t = poll(&mut actor, t, 1.5, false, |_| stop);
        assert!(!actor.gaze.active());
        assert!(actor.step(Instant::now(), t, None, Activity::Free, 1.0));

        // Moving three body heights away is not watched, nor is a pet walking or held.
        let t = poll(&mut actor, t, 1.0, false, |t| {
            feet + Point::new(420.0 + 30.0 * t.sin(), 0.0)
        });
        assert!(!actor.gaze.active());
        actor.simulation.as_mut().unwrap().critter.state = State::Walk {
            target: feet.x + 300.0,
            wall: None,
        };
        poll(&mut actor, t, 1.0, false, near);
        assert!(!actor.gaze.active());
    }

    #[test]
    fn a_cursor_rushing_past_startles_a_standing_pet_which_then_looks_where_it_went() {
        let mut actor = actor(Mode::Desktop);
        let feet = settled(&mut actor, State::Idle(60.0));
        let rush = |t: f64| feet + Point::new(-300.0 + 6_000.0 * t, -70.0);
        actor.observe_pointer(0.0, rush(0.0), false, Activity::Free, 1.0);
        assert!(actor.observe_pointer(1.0 / 30.0, rush(1.0 / 30.0), false, Activity::Free, 1.0));
        assert!(matches!(
            state(&actor),
            State::React {
                kind: Reaction::Startle,
                ..
            }
        ));
        let gone = rush(1.0 / 30.0);
        // Halfway through, it turns toward the cursor's way, then stands as before.
        let t = poll(&mut actor, 2.0 / 30.0, 0.6, false, |_| gone);
        assert!(actor.gaze.active());
        let t = poll(&mut actor, t, 1.0, false, |_| gone);
        assert!(matches!(state(&actor), State::Idle(_)));
        // Not again within six seconds.
        let again = |dt: f64| feet + Point::new(300.0 - 6_000.0 * dt, -70.0);
        actor.observe_pointer(t, again(0.0), false, Activity::Free, 1.0);
        actor.observe_pointer(
            t + 1.0 / 30.0,
            again(1.0 / 30.0),
            false,
            Activity::Free,
            1.0,
        );
        assert!(matches!(state(&actor), State::Idle(_)));

        // A seated pet only turns its head to look.
        let mut seated = super::tests::actor(Mode::Desktop);
        let feet = settled(&mut seated, State::Seated(60.0));
        let rush = |t: f64| feet + Point::new(-300.0 + 6_000.0 * t, -70.0);
        seated.observe_pointer(0.0, rush(0.0), false, Activity::Free, 1.0);
        seated.observe_pointer(1.0 / 30.0, rush(1.0 / 30.0), false, Activity::Free, 1.0);
        assert!(matches!(state(&seated), State::Seated(_)));
        let gone = rush(1.0 / 30.0);
        poll(&mut seated, 2.0 / 30.0, 0.3, false, |_| gone);
        assert!(seated.gaze.active());
    }

    /// Strokes of 40 points across the head, one every 0.2 seconds.
    fn stroking(feet: Point) -> impl Fn(f64) -> Point {
        move |t: f64| {
            let phase = (t / 0.2).fract();
            let up = ((t / 0.2) as u32).is_multiple_of(2);
            let x = if up {
                -20.0 + 40.0 * phase
            } else {
                20.0 - 40.0 * phase
            };
            feet + Point::new(x, -118.0)
        }
    }

    #[test]
    fn strokes_over_the_head_nuzzle_and_a_long_rub_rolls_the_pet_over() {
        let mut actor = actor(Mode::Desktop);
        let feet = settled(&mut actor, State::Idle(60.0));
        let t = poll(&mut actor, 0.0, 1.0, true, stroking(feet));
        assert!(matches!(
            state(&actor),
            State::React {
                kind: Reaction::Nuzzle,
                ..
            }
        ));
        let t = poll(&mut actor, t, 3.4, true, stroking(feet));
        assert!(matches!(
            state(&actor),
            State::React {
                kind: Reaction::Tickle,
                ..
            }
        ));
        let t = poll(&mut actor, t, 3.6, false, |_| feet - Point::new(0.0, 300.0));
        assert!(matches!(state(&actor), State::Idle(_)));

        // The same strokes with a button down, or away from the head, do nothing.
        let mut pressed = super::tests::actor(Mode::Desktop);
        let feet = settled(&mut pressed, State::Idle(60.0));
        assert!(pressed.pointer_down(Instant::now(), feet - Point::new(0.0, 118.0)));
        poll(&mut pressed, 0.0, 1.5, true, |t| {
            stroking(feet)(t) + Point::new(0.0, 0.0001 * t)
        });
        assert!(!matches!(state(&pressed), State::React { .. }));
        let mut beside = super::tests::actor(Mode::Desktop);
        let feet = settled(&mut beside, State::Idle(60.0));
        poll(&mut beside, 0.0, 1.5, false, stroking(feet));
        assert!(matches!(state(&beside), State::Idle(_)));

        // Watch-only mode lets every click through but still feels the strokes.
        let mut watching = super::tests::actor(Mode::Desktop);
        let feet = settled(&mut watching, State::Idle(60.0));
        watching.set_click_through(true);
        poll(&mut watching, t, 1.0, true, stroking(feet));
        assert!(matches!(
            state(&watching),
            State::React {
                kind: Reaction::Nuzzle,
                ..
            }
        ));
    }

    #[test]
    fn a_cursor_left_still_for_five_minutes_puts_the_pet_to_sleep_and_a_nudge_wakes_it() {
        let mut actor = actor(Mode::Desktop);
        let feet = settled(&mut actor, State::Idle(1e6));
        actor.simulation.as_mut().unwrap().critter.state = State::Idle(1e6);
        let rest = feet + Point::new(700.0, -400.0);
        // A nudge just before the five minutes are up starts the count again.
        let t = poll(&mut actor, 0.0, 290.0, false, |_| rest);
        let t = poll(&mut actor, t, 0.1, false, |_| rest + Point::new(1.0, 0.0));
        let t = poll(&mut actor, t, 20.0, false, |_| rest + Point::new(1.0, 0.0));
        assert!(!actor.simulation.as_ref().unwrap().critter.asleep());
        let moved = rest + Point::new(1.0, 0.0);
        let t = poll(&mut actor, t, 285.0, false, |_| moved);
        let sim = actor.simulation.as_ref().unwrap();
        assert!(matches!(
            sim.critter.state,
            State::Sleep { lying: true, .. }
        ));
        // Sound asleep: every slow frame is drawn, with "Z z" over the head.
        let t = poll(&mut actor, t, 5.0, false, |_| moved);
        assert!(actor.dozing());
        let held = actor.step(Instant::now(), t, None, Activity::Free, 1.0);
        assert!(!held);
        assert_eq!(actor.frame_rate(144, held), crate::motion::HELD_RATE);
        assert!(matches!(actor.scene_art(), Some(SceneArt::Doze { .. })));
        assert!(
            actor
                .walk_off(&[SCREEN, NEXT_SCREEN], 0, 148.0, None, Activity::Free)
                .is_none()
        );
        // Any move of the cursor wakes it: a start, a look around, up and a stretch.
        assert!(actor.observe_pointer(t, moved + Point::new(0.0, 1.0), false, Activity::Free, 1.0));
        assert!(matches!(state(&actor), State::Wake { lying: true, .. }));
        assert!(!actor.dozing());
        let mut names = Vec::new();
        let mut time = t;
        while !matches!(state(&actor), State::Idle(_)) {
            time = poll(&mut actor, time, 0.1, false, |_| {
                moved + Point::new(0.0, 1.0)
            });
            let name = state(&actor).name();
            if names.last() != Some(&name) {
                names.push(name);
            }
            assert!(time - t < 20.0, "{names:?}");
        }
        assert_eq!(names[..3], ["wake", "rise", "stretch"]);
    }

    #[test]
    fn shaking_a_held_pet_hard_makes_it_dizzy_once_it_lands() {
        for (amplitude, dizzy) in [(70.0, true), (15.0, false)] {
            let mut actor = actor(Mode::Desktop);
            let feet = settled(&mut actor, State::Idle(5.0));
            let now = Instant::now();
            let grip = feet - Point::new(0.0, 70.0);
            assert!(actor.pointer_down(now, grip));
            let lifted = grip - Point::new(0.0, 400.0);
            let swing = |t: f64| {
                let phase = (t / 0.27).fract();
                let x = if ((t / 0.27) as u32).is_multiple_of(2) {
                    phase
                } else {
                    1.0 - phase
                };
                lifted + Point::new(amplitude * (2.0 * x - 1.0), 0.0)
            };
            let mut t = 0.0;
            while t < 1.6 {
                actor.step(now, t, Some(swing(t)), Activity::Free, 1.0);
                actor.observe_pointer(t, swing(t), false, Activity::Free, 1.0);
                t += 1.0 / 30.0;
            }
            assert!(matches!(state(&actor), State::Held));
            let still = swing(t);
            actor.step(
                now + Duration::from_secs(2),
                t,
                Some(still),
                Activity::Free,
                1.0,
            );
            assert!(actor.release(now + Duration::from_secs(2), t, still, Activity::Free));
            let mut saw = false;
            for _ in 0..240 {
                t += 1.0 / 60.0;
                actor.step(now, t, None, Activity::Free, 1.0);
                if matches!(
                    state(&actor),
                    State::React {
                        kind: Reaction::Dizzy,
                        ..
                    }
                ) {
                    saw = true;
                    assert!(matches!(actor.scene_art(), Some(SceneArt::Stars { .. })));
                }
            }
            assert_eq!(saw, dizzy, "amplitude {amplitude}");
        }
    }

    // M23: the local clock, and windows that appear.

    thread_local! {
        static TIME: std::cell::Cell<Option<LocalTime>> = const { std::cell::Cell::new(None) };
    }

    fn fake_clock() -> Option<LocalTime> {
        TIME.with(std::cell::Cell::get)
    }

    fn set_time(day: u8, hour: u8, minute: u8) -> Day {
        let time = LocalTime::new(2026, 12, day, hour, minute).unwrap();
        TIME.with(|cell| cell.set(Some(time)));
        time.day
    }

    /// Polls and steps a pet left alone with a still cursor; returns the time reached and
    /// the days of every greeting handed over to be saved.
    fn alone(actor: &mut Actor, start: f64, seconds: f64, waves: &mut Vec<Day>) -> f64 {
        let cursor = Point::new(5.0, 5.0);
        let now = Instant::now();
        let mut t = start;
        for _ in 0..(seconds * 30.0).round() as u32 {
            actor.observe_pointer(t, cursor, false, Activity::Free, 1.0);
            actor.step(now, t, None, Activity::Free, 1.0);
            waves.extend(actor.take_greeting());
            t += 1.0 / 30.0;
        }
        t
    }

    #[test]
    fn the_first_settled_stand_on_the_ground_each_day_waves_at_the_screen_once() {
        let mut actor = actor(Mode::Desktop);
        let today = set_time(9, 8, 15);
        actor.keep_time(fake_clock, None);
        let mut waves = Vec::new();
        let t = alone(&mut actor, 0.0, 0.5, &mut waves);
        assert!(matches!(
            state(&actor),
            State::React {
                kind: Reaction::Wave,
                ..
            }
        ));
        assert_eq!(waves, [today]);
        assert_eq!(
            actor.simulation.as_ref().unwrap().facing_yaw(&actor.pet),
            0.0
        );
        // Once only, however late the day gets.
        let t = alone(&mut actor, t, 20.0, &mut waves);
        set_time(9, 23, 30);
        let t = alone(&mut actor, t, 20.0, &mut waves);
        assert_eq!(waves, [today]);
        // Past midnight it is a new day: the next settled stand on the ground waves again.
        let tomorrow = set_time(10, 0, 5);
        alone(&mut actor, t, 90.0, &mut waves);
        assert_eq!(waves, [today, tomorrow]);

        // A day already saved as greeted, or another mode: no wave.
        let mut greeted = super::tests::actor(Mode::Desktop);
        greeted.keep_time(fake_clock, Some(tomorrow));
        let mut none = Vec::new();
        alone(&mut greeted, 0.0, 10.0, &mut none);
        assert!(none.is_empty());
        let mut staying = super::tests::actor(Mode::Desktop);
        staying.keep_time(fake_clock, None);
        let now = Instant::now();
        let mut t = 0.0;
        while t < 5.0 {
            staying.observe_pointer(t, Point::new(5.0, 5.0), false, Activity::Stay, 1.0);
            staying.step(now, t, None, Activity::Stay, 1.0);
            assert!(staying.take_greeting().is_none());
            t += 1.0 / 30.0;
        }
        // Without a clock the pet keeps no days.
        let mut timeless = super::tests::actor(Mode::Desktop);
        alone(&mut timeless, 0.0, 5.0, &mut none);
        assert!(none.is_empty());
    }

    #[test]
    fn late_at_night_a_still_cursor_sends_the_pet_to_sleep_after_two_minutes() {
        for (hour, asleep_by) in [(23, true), (3, true), (14, false)] {
            let mut actor = actor(Mode::Desktop);
            let today = set_time(9, hour, 0);
            actor.keep_time(fake_clock, Some(today));
            let mut waves = Vec::new();
            let t = alone(&mut actor, 0.0, 119.0, &mut waves);
            assert!(
                !actor.simulation.as_ref().unwrap().critter.asleep(),
                "{hour}"
            );
            let mut slept = false;
            let mut t = t;
            while t < 160.0 && !slept {
                t = alone(&mut actor, t, 1.0, &mut waves);
                slept = actor.simulation.as_ref().unwrap().critter.asleep();
            }
            assert_eq!(slept, asleep_by, "{hour}:00");
        }
    }

    #[test]
    fn a_window_that_appears_turns_the_head_but_a_first_snapshot_or_a_new_order_do_not() {
        let mut actor = actor(Mode::Pet);
        let feet = settled(&mut actor, State::Idle(6.0));
        let window = |id, left: f64| Window {
            id,
            rect: Rect::from_origin_size(Point::new(left, 300.0), Point::new(400.0, 300.0)),
        };
        let (a, b) = (window(1, 100.0), window(2, 300.0));
        let opened = window(3, feet.x + 300.0);
        let elsewhere = Window {
            id: 4,
            rect: Rect::from_origin_size(Point::new(2400.0, 300.0), Point::new(400.0, 300.0)),
        };
        assert!(!actor.observe_windows(&[a, b], Activity::Free));
        assert!(!actor.observe_windows(&[b, a], Activity::Free));
        assert!(!actor.observe_windows(&[elsewhere, b, a], Activity::Free));
        assert!(!actor.observe_windows(&[b], Activity::Free));
        assert!(actor.observe_windows(&[opened, b], Activity::Free));
        assert_eq!(state(&actor).name(), "notice");
        // The head turns toward the window, at the animation tier, then turns back.
        let t = poll(&mut actor, 0.0, 0.5, false, |_| {
            feet + Point::new(-700.0, -500.0)
        });
        let (yaw, _) = actor.gaze.turn();
        assert!(yaw > 0.3, "{yaw}");
        let held = actor.step(Instant::now(), t, None, Activity::Free, 1.0);
        assert!(!held);
        assert_eq!(actor.frame_rate(144, held), 30);
        poll(&mut actor, t, 1.2, false, |_| {
            feet + Point::new(-700.0, -500.0)
        });
        assert_ne!(state(&actor).name(), "notice");

        // Paused or hidden, the snapshot is forgotten: the next one only sets the baseline.
        let mut resumed = super::tests::actor(Mode::Pet);
        settled(&mut resumed, State::Idle(6.0));
        assert!(!resumed.observe_windows(&[a], Activity::Free));
        resumed.forget_windows();
        assert!(!resumed.observe_windows(&[opened, a], Activity::Free));
        // Another mode, or a pet in hand: no look.
        let mut following = super::tests::actor(Mode::Pet);
        settled(&mut following, State::Idle(6.0));
        assert!(!following.observe_windows(&[a], Activity::Follow));
        assert!(!following.observe_windows(&[opened, a], Activity::Follow));
        let mut holding = super::tests::actor(Mode::Pet);
        let grip = settled(&mut holding, State::Idle(6.0));
        assert!(!holding.observe_windows(&[a], Activity::Free));
        assert!(holding.pointer_down(Instant::now(), grip));
        assert!(!holding.observe_windows(&[opened, a], Activity::Free));
    }
}
