use super::common::{
    Drag, Options, PREVIEW_YAW, Simulation, demo_action, demo_cycle, edge_margin, make_track,
    neighbor, render_center, screen_at, viewport_size,
};
use crate::animation::Animator;
use crate::behavior::{Input, State};
use crate::model::Pet;
use crate::motion::{Mode, Point, Track};
use crate::prop::{PropKind, PropPhase};
use crate::scene::{self, Cue};
use crate::scene_art::SceneArt;
use crate::settings::Activity;
use crate::world::{GROUND, Rect, Window};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

const DRAG_DISTANCE: f64 = 5.0;
const POKE_TIME: Duration = Duration::from_millis(250);

#[derive(Clone, Copy)]
struct Press {
    at: Instant,
    cursor: Point,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Preview {
    Rain,
    Door,
}

fn preview_scene(pet: &Pet, mut time: f64) -> Option<(Preview, f64)> {
    time -= 0.5;
    if pet.body.rain {
        if (0.0..scene::RAIN_END).contains(&time) {
            return Some((Preview::Rain, time));
        }
        time -= scene::RAIN_END + 0.7;
    }
    (pet.body.door && (0.0..scene::DOOR_END).contains(&time)).then_some((Preview::Door, time))
}

fn preview_length(pet: &Pet) -> f64 {
    1.2 + if pet.body.rain {
        scene::RAIN_END + 0.7
    } else {
        0.0
    } + if pet.body.door { scene::DOOR_END } else { 0.0 }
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
        }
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
            let length = if self.pet.body.rain || self.pet.body.door || self.mode == Mode::Scenes {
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
        let freeze = self.simulation.as_ref().is_some_and(|sim| {
            sim.holds_pose(elapsed, f64::from(self.pet.rig.clips[action.clip].duration))
        }) || (self.mode == Mode::Still && self.drag.is_none());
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
        self.mode.frame_rate(refresh_hz, moving, held)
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
        self.scene_cue().and_then(|cue| cue.art)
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
            None => normal,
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
        } else {
            self.center = cursor - drag.offset;
        }
        true
    }

    /// Cancels a press or drag without a poke or throw, as when the overlay hides.
    pub fn cancel_pointer(&mut self) {
        self.cancel_prop();
        self.press = None;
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
                State::Poke(_) | State::Look(_) | State::Rain { .. }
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
}
