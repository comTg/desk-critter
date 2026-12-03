use crate::motion::Point;
use crate::settings::Activity;
use crate::world::{Edge, GROUND, Surface, SurfaceId, World};
use std::f32::consts::FRAC_PI_2;

const GRAVITY: f64 = 1_180.0;
pub const DEFAULT_WALK_SPEED: f64 = 106.0;
pub const DEFAULT_CLIMB_SPEED: f64 = 135.0;
const MAX_WINDOW_SHIFT: f64 = 92.0;
const MAX_WALL_REACH: f64 = 210.0;
const MIN_CLIMB: f64 = 48.0;
// Apex heights above the higher end of a jump and of the hop onto a window top.
const JUMP_RISE: f64 = 55.0;
const HOP_RISE: f64 = 24.0;
/// How far a pet at rest turns from the camera toward the side it faces, in radians.
pub const REST_YAW: f32 = 0.68;
pub const SHADOW_FADE: f64 = 0.15;

pub const CLIMB_TOP_SAMPLES: usize = 25;

#[derive(Clone, Copy, Debug)]
pub struct ClimbTop {
    pub duration: f64,
    /// Authored forward and upward progress, normalized to the two support points.
    pub samples: [(f32, f32); CLIMB_TOP_SAMPLES],
}

impl ClimbTop {
    pub fn position(&self, time: f64, down: bool, base: Point, top: Point) -> Point {
        let progress = (time / self.duration).clamp(0.0, 1.0);
        let progress = if down { 1.0 - progress } else { progress };
        let last = self.samples.len() - 1;
        let key = progress * last as f64;
        let i = (key as usize).min(last - 1);
        let alpha = key - i as f64;
        let (x, y) = self.samples[i];
        let (next_x, next_y) = self.samples[i + 1];
        let mix = |a: f32, b: f32| f64::from(a) + alpha * (f64::from(b) - f64::from(a));
        Point::new(
            base.x + (top.x - base.x) * mix(x, next_x),
            base.y + (top.y - base.y) * mix(y, next_y),
        )
    }
}

/// Pet measurements in points at medium size. Lengths scale with the world's size.
#[derive(Clone, Copy, Debug)]
pub struct Body {
    pub walk_speed: f64,
    pub climb_speed: f64,
    /// Feet to the front-most point of the climb clip, kept as the gap to the wall line.
    pub wall_gap: f64,
    /// Feet to the top of the gripping hands while climbing.
    pub grip_reach: f64,
    /// One body length, kept between an edge and a landing beside it.
    pub length: f64,
    pub climb_top: Option<ClimbTop>,
    pub lie_seconds: Option<f64>,
    pub poke_seconds: Option<f64>,
    pub peek_seconds: Option<f64>,
    pub can_think: bool,
}

impl Default for Body {
    fn default() -> Self {
        Self {
            walk_speed: DEFAULT_WALK_SPEED,
            climb_speed: DEFAULT_CLIMB_SPEED,
            wall_gap: 0.0,
            grip_reach: 0.0,
            length: 0.0,
            climb_top: None,
            lie_seconds: None,
            poke_seconds: None,
            peek_seconds: None,
            can_think: false,
        }
    }
}

#[derive(Clone, Copy)]
pub enum Input {
    Free,
    Poke(f64),
    Hold(Point),
    Release { feet: Point, velocity: Point },
}

#[derive(Clone, Copy, Debug)]
pub enum State {
    Idle(f64),
    Walk {
        target: f64,
        wall: Option<SurfaceId>,
    },
    Sit(f64),
    Lie(f64),
    Rise(f64),
    Think(f64),
    Poke(f64),
    Proud(f64),
    Look(f64),
    Peek {
        remaining: f64,
        wall: SurfaceId,
    },
    Climb(f64),
    Traverse {
        elapsed: f64,
        down: bool,
    },
    Descend {
        origin: f64,
    },
    Jump {
        velocity: Point,
        wall: Option<SurfaceId>,
    },
    Fall(Point),
    Land(f64),
    Held,
}

impl State {
    pub fn animation(self) -> (&'static str, bool) {
        match self {
            Self::Idle(_) => ("idle", true),
            Self::Walk { .. } => ("walk", true),
            Self::Sit(_) | Self::Proud(_) => ("sit", false),
            Self::Lie(_) | Self::Rise(_) => ("lie", false),
            Self::Think(_) | Self::Look(_) => ("think", false),
            Self::Poke(_) => ("poke", false),
            Self::Peek { .. } => ("peek", false),
            Self::Climb(_) | Self::Descend { .. } => ("climb", true),
            Self::Traverse { .. } => ("climb-top", false),
            Self::Jump { .. } | Self::Fall(_) => ("fall", true),
            Self::Land(_) => ("land", false),
            Self::Held => ("dangle", true),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Jump { .. } => "jump",
            Self::Held => "held",
            Self::Proud(_) => "proud",
            Self::Look(_) => "look",
            Self::Rise(_) => "rise",
            Self::Traverse { down: true, .. } => "climb-down",
            Self::Descend { .. } => "descend",
            _ => self.animation().0,
        }
    }

    pub fn animated_at_refresh_rate(self) -> bool {
        matches!(
            self,
            Self::Walk { .. }
                | Self::Peek { .. }
                | Self::Climb(_)
                | Self::Traverse { .. }
                | Self::Descend { .. }
                | Self::Jump { .. }
                | Self::Fall(_)
                | Self::Held
        )
    }

    pub fn holds_final_pose(self) -> bool {
        matches!(
            self,
            Self::Sit(_) | Self::Lie(_) | Self::Think(_) | Self::Proud(_) | Self::Look(_)
        )
    }

    /// Shadow opacity once a fade settles: only while resting on a horizontal surface.
    pub fn shadow(self) -> f32 {
        if self.holds_final_pose()
            || matches!(
                self,
                Self::Idle(_)
                    | Self::Walk { .. }
                    | Self::Land(_)
                    | Self::Rise(_)
                    | Self::Poke(_)
                    | Self::Peek { .. }
            )
        {
            1.0
        } else {
            0.0
        }
    }
}

/// Moves the shadow opacity toward the state's, crossing the full range in `SHADOW_FADE`.
pub fn fade_shadow(opacity: f32, state: State, seconds: f64) -> f32 {
    let step = (seconds.max(0.0) / SHADOW_FADE) as f32;
    let target = state.shadow();
    // Land exactly on the target so a settled shadow compares equal to it, and let rounding
    // in the per-frame steps finish within SHADOW_FADE rather than one frame later.
    if (target - opacity).abs() <= step + 1e-4 {
        target
    } else {
        opacity + (target - opacity).signum() * step
    }
}

#[derive(Clone, Copy)]
struct Attachment {
    id: SurfaceId,
    origin: Point,
}

#[derive(Clone, Copy)]
pub struct Critter {
    pub feet: Point,
    pub state: State,
    pub facing: f32,
    pub body: Body,
    attachment: Option<Attachment>,
    tossed: bool,
    favorite_window: Option<u32>,
    look_at: Option<f64>,
    random: u64,
    special_cooldown: f64,
}

impl Critter {
    pub fn new(world: &World, seed: u64) -> Self {
        let mut critter = Self {
            feet: Point::new(
                (world.bounds.left + world.bounds.right) * 0.5,
                world.bounds.bottom,
            ),
            state: State::Idle(0.0),
            facing: 1.0,
            body: Body::default(),
            attachment: None,
            tossed: false,
            favorite_window: None,
            look_at: None,
            random: seed,
            special_cooldown: 0.0,
        };
        critter.attach(world.at(GROUND, critter.feet).expect("screen ground"));
        critter.idle();
        critter
    }

    pub fn support(self) -> Option<SurfaceId> {
        self.attachment.map(|attachment| attachment.id)
    }

    /// Model yaw: the walk angle while walking, side-on and facing the wall while climbing.
    pub fn yaw(self, walk_yaw: f32) -> f32 {
        let angle = match self.state {
            State::Walk { .. } | State::Peek { .. } => walk_yaw,
            State::Lie(_) | State::Rise(_) => 1.0,
            State::Climb(_) | State::Traverse { .. } | State::Descend { .. } => FRAC_PI_2,
            _ => REST_YAW,
        };
        self.facing * angle
    }

    fn attach(&mut self, surface: Surface) {
        self.attachment = Some(Attachment {
            id: surface.id,
            origin: surface.origin,
        });
    }

    fn idle(&mut self) {
        self.state = State::Idle(3.0 + 4.0 * self.unit_random());
    }

    pub fn cancel_look(&mut self) {
        self.look_at = None;
        if matches!(self.state, State::Look(_)) {
            self.idle();
        }
    }

    pub fn cancel_peek(&mut self) {
        if matches!(self.state, State::Peek { .. }) {
            self.idle();
        }
    }

    fn roomy_perch(self, world: &World, top: Surface) -> Option<u32> {
        if top.horizontal() && top.end - top.start >= self.body.length * world.size {
            top.id.window
        } else {
            None
        }
    }

    fn favor_window(&mut self) -> Option<u32> {
        self.favorite_window.filter(|_| self.unit_random() < 0.65)
    }

    fn start_special_cooldown(&mut self) {
        self.special_cooldown = 18.0 + 12.0 * self.unit_random();
    }

    fn unit_random(&mut self) -> f64 {
        self.random = self.random.wrapping_add(0x9e3779b97f4a7c15);
        let mut value = self.random;
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d049bb133111eb);
        ((value ^ (value >> 31)) >> 11) as f64 / (1_u64 << 53) as f64
    }

    fn face(&mut self, direction: f64) {
        if direction != 0.0 {
            self.facing = direction.signum() as f32;
        }
    }

    fn wall_gap(self, world: &World) -> f64 {
        self.body.wall_gap * world.size
    }

    /// The point of a support the feet rest on: the feet themselves, or the wall line beside them.
    fn contact(self, world: &World, id: SurfaceId, feet: Point) -> Point {
        if id.edge == Edge::Top {
            feet
        } else {
            feet + Point::new(wall_facing(id) * self.wall_gap(world), 0.0)
        }
    }

    /// The feet height at which the gripping hands reach the top of a window side.
    fn climb_top(self, world: &World, wall: Surface) -> f64 {
        (wall.start + self.body.grip_reach * world.size).min(wall.end)
    }

    /// Where on `surface` the pet stands to start up `wall`, with its front at the wall line.
    fn approach(self, world: &World, surface: Surface, wall: Surface) -> Option<f64> {
        let x = wall.fixed - wall_facing(wall.id) * self.wall_gap(world);
        let rise = surface.fixed - wall.end;
        let reaches =
            rise.abs() <= 1e-6 || (surface.id == GROUND && (0.0..=MAX_WALL_REACH).contains(&rise));
        (surface.contains(surface.point(x))
            && reaches
            && wall.end - self.climb_top(world, wall) >= MIN_CLIMB)
            .then_some(x)
    }

    pub fn relocate(&mut self, world: &World, feet: Point, ground: bool) {
        self.feet = world.bounds.clamp(feet);
        self.attachment = None;
        self.tossed = false;
        self.look_at = None;
        if ground || self.feet.y == world.bounds.bottom {
            self.feet.y = world.bounds.bottom;
            self.attach(world.at(GROUND, self.feet).expect("screen ground"));
            self.idle();
        } else {
            self.state = State::Fall(Point::default());
        }
    }
}

/// The direction a pet climbing a window side faces: toward the window.
fn wall_facing(id: SurfaceId) -> f64 {
    match id.edge {
        Edge::Right => -1.0,
        _ => 1.0,
    }
}

pub fn step(world: &World, pet: Critter, seconds: f64, input: Input) -> Critter {
    step_with_activity(world, pet, seconds, input, Activity::Free, Point::default())
}

pub fn step_with_activity(
    world: &World,
    mut pet: Critter,
    seconds: f64,
    input: Input,
    activity: Activity,
    cursor: Point,
) -> Critter {
    let dt = seconds.clamp(0.0, 0.1);
    pet.special_cooldown = (pet.special_cooldown - dt).max(0.0);
    match input {
        Input::Hold(feet) => {
            pet.feet = world.bounds.clamp(feet);
            pet.state = State::Held;
            pet.attachment = None;
            pet.tossed = false;
            pet.look_at = None;
            return pet;
        }
        Input::Release { feet, velocity } => {
            pet.feet = world.bounds.clamp(feet);
            pet.face(velocity.x);
            pet.state = State::Fall(velocity);
            pet.attachment = None;
            pet.tossed = true;
            pet.look_at = None;
            return pet;
        }
        Input::Free | Input::Poke(_) => {}
    }

    let previous_support = pet.support();
    let surface = follow_support(world, &mut pet);
    if activity != Activity::Free {
        pet.cancel_look();
        pet.cancel_peek();
    } else if surface.is_none()
        && pet.body.can_think
        && previous_support.is_some_and(|id| {
            id.edge == Edge::Top && id.window.is_some() && id.window == pet.favorite_window
        })
    {
        pet.look_at = Some(pet.feet.x);
    }
    if let Input::Poke(x) = input
        && let Some(seconds) = pet.body.poke_seconds
        && surface.is_some_and(Surface::horizontal)
        && !matches!(pet.state, State::Poke(_) | State::Land(_))
    {
        pet.face(x - pet.feet.x);
        pet.state = State::Poke(seconds);
        return pet;
    }
    let reacting = matches!(pet.state, State::Poke(_) | State::Proud(_))
        || (pet.tossed && matches!(pet.state, State::Land(_)));
    if let Some(surface) = surface
        && activity != Activity::Free
        && !reacting
    {
        if !surface.horizontal() {
            pet.attachment = None;
            pet.state = State::Fall(Point::default());
        } else if activity == Activity::Stay {
            pet.state = State::Sit(0.0);
        } else {
            let target = cursor.x.clamp(surface.start, surface.end);
            if (target - pet.feet.x).abs() > 14.0 || (target != cursor.x && target != pet.feet.x) {
                pet.state = State::Walk { target, wall: None };
            } else {
                pet.state = State::Idle(0.0);
            }
        }
        if !matches!(pet.state, State::Walk { .. }) {
            return pet;
        }
    }
    match pet.state {
        State::Idle(ref mut time)
        | State::Sit(ref mut time)
        | State::Lie(ref mut time)
        | State::Rise(ref mut time)
        | State::Think(ref mut time)
        | State::Poke(ref mut time)
        | State::Proud(ref mut time)
        | State::Look(ref mut time)
        | State::Land(ref mut time) => {
            if *time > dt {
                *time -= dt;
            } else if let Some(surface) = surface {
                match pet.state {
                    State::Idle(_) => choose_activity(world, &mut pet, surface),
                    State::Lie(_) if let Some(duration) = pet.body.lie_seconds => {
                        pet.state = State::Rise(duration);
                    }
                    State::Land(_) if std::mem::take(&mut pet.tossed) => {
                        pet.state = State::Proud(3.0);
                    }
                    State::Land(_) if let Some(x) = pet.look_at.take() => {
                        pet.face(x - pet.feet.x);
                        pet.state = State::Look(1.5);
                    }
                    _ => pet.idle(),
                }
            }
        }
        State::Walk { target, wall } => {
            if let Some(surface) = surface {
                let target = target.clamp(surface.start, surface.end);
                let distance = target - pet.feet.x;
                pet.face(distance);
                let stride = pet.body.walk_speed * dt;
                if distance.abs() <= stride {
                    pet.feet.x = target;
                    if !wall.is_some_and(|id| start_climb(world, &mut pet, id)) {
                        pet.idle();
                    }
                } else {
                    pet.feet.x += distance.signum() * stride;
                }
            }
        }
        State::Peek { remaining, wall } => {
            if let Some(top) = surface {
                if let Some(side) = wall_at_descent_start(world, &pet, top, wall) {
                    if remaining > dt {
                        pet.state = State::Peek {
                            remaining: remaining - dt,
                            wall,
                        };
                    } else {
                        start_descent(&mut pet, side);
                    }
                } else {
                    pet.cancel_peek();
                }
            }
        }
        State::Climb(target) => {
            if let Some(surface) = surface {
                let target = target.clamp(surface.start, surface.end);
                let distance = target - pet.feet.y;
                let stride = pet.body.climb_speed * dt;
                if distance.abs() <= stride {
                    pet.feet.y = target;
                    finish_climb(world, &mut pet, surface);
                } else {
                    pet.feet.y += distance.signum() * stride;
                }
            }
        }
        State::Traverse { elapsed, down } => {
            if let Some(wall) = surface {
                traverse(world, &mut pet, wall, elapsed + dt, down);
            }
        }
        State::Descend { .. } => {
            if let Some(wall) = surface {
                let stride = pet.body.climb_speed * dt;
                pet.feet.y = (pet.feet.y + stride).min(wall.end);
                if pet.feet.y >= wall.end {
                    finish_climb(world, &mut pet, wall);
                }
            }
        }
        State::Jump { velocity, wall } => fly(world, &mut pet, velocity, wall, dt),
        State::Fall(velocity) => fly(world, &mut pet, velocity, None, dt),
        State::Held => {}
    }
    pet
}

fn follow_support(world: &World, pet: &mut Critter) -> Option<Surface> {
    let support = pet.attachment?;
    let previous = pet.feet;
    let contact = pet.contact(world, support.id, previous);
    let traversing = matches!(pet.state, State::Traverse { .. });
    let surface = world
        .surfaces
        .iter()
        .copied()
        .filter(|surface| surface.id == support.id)
        .find(|surface| {
            let shift = surface.origin - support.origin;
            // A climbing body sits beside its wall, so it must also stay within bounds.
            let feet = previous + shift;
            shift.x.hypot(shift.y) <= MAX_WINDOW_SHIFT
                && if traversing {
                    traversal_points(world, pet, *surface).is_some()
                } else {
                    surface.contains(contact + shift)
                        && (surface.horizontal() || world.bounds.clamp(feet) == feet)
                }
        });
    if let Some(surface) = surface {
        let shift = surface.origin - support.origin;
        pet.feet = previous + shift;
        pet.attach(surface);
        match &mut pet.state {
            State::Walk { target, .. } => *target += shift.x,
            State::Climb(target) => *target += shift.y,
            State::Descend { origin } => *origin += shift.y,
            _ => {}
        }
    } else {
        pet.feet = world.bounds.clamp(previous);
        pet.attachment = None;
        pet.tossed = false;
        pet.state = State::Fall(Point::default());
    }
    surface
}

fn choose_activity(world: &World, pet: &mut Critter, surface: Surface) {
    if pet.favorite_window.is_some_and(|id| {
        !world
            .surfaces
            .iter()
            .any(|surface| surface.id.window == Some(id))
    }) {
        pet.favorite_window = None;
    }
    pet.favorite_window = pet
        .favorite_window
        .or_else(|| pet.roomy_perch(world, surface));
    let roll = pet.unit_random();
    let ground = surface.id == GROUND;
    let at_window_end =
        !ground && (pet.feet.x - surface.start <= 1.0 || surface.end - pet.feet.x <= 1.0);
    // Allow a visit to end sooner than a new climb or jump from the ground.
    let (leave, cooldown) = if ground { (0.08, 0.0) } else { (0.55, 12.0) };
    if pet.special_cooldown <= cooldown {
        if !ground
            && (roll < 0.18 || at_window_end)
            && let Some((wall, x)) = choose_descent(world, pet, surface)
        {
            pet.state = State::Walk {
                target: x,
                wall: Some(wall),
            };
            pet.start_special_cooldown();
            return;
        }
        if roll < leave || at_window_end {
            if let Some(velocity) = choose_jump(world, pet, surface) {
                pet.face(velocity.x);
                pet.state = State::Jump {
                    velocity,
                    wall: None,
                };
                pet.attachment = None;
                pet.start_special_cooldown();
                return;
            }
            if !ground && !at_window_end {
                // Nothing to jump to from the middle of a window top: head for an end,
                // where the arc down to the ground clears the window.
                let target = if pet.unit_random() < 0.5 {
                    surface.start
                } else {
                    surface.end
                };
                pet.state = State::Walk { target, wall: None };
                return;
            }
        }
        if roll < 0.16
            && let Some((wall, x)) = choose_wall(world, pet, surface)
        {
            pet.state = State::Walk {
                target: x,
                wall: Some(wall),
            };
            pet.start_special_cooldown();
            return;
        }
    }

    let rest_threshold = if ground { 0.58 } else { 0.72 };
    if roll >= rest_threshold {
        let clearance = pet.body.length * world.size * 0.5;
        let room_to_lie = ground
            && pet.feet.x - surface.start >= clearance
            && surface.end - pet.feet.x >= clearance;
        let duration = pet.unit_random();
        pet.state = if roll >= 0.91 && pet.body.lie_seconds.is_some() && room_to_lie {
            State::Lie(12.0 + 12.0 * duration)
        } else if roll < 0.78 && pet.body.can_think {
            State::Think(5.0 + 5.0 * duration)
        } else {
            State::Sit(if ground {
                8.0 + 7.0 * duration
            } else {
                5.0 + 4.0 * duration
            })
        };
        return;
    }

    let direction = if pet.unit_random() < 0.5 { -1.0 } else { 1.0 };
    let distance = 40.0 + 125.0 * pet.unit_random();
    let mut target = (pet.feet.x + direction * distance).clamp(surface.start, surface.end);
    if (target - pet.feet.x).abs() < 22.0 {
        target = (pet.feet.x - direction * distance).clamp(surface.start, surface.end);
    }
    pet.state = State::Walk { target, wall: None };
}

fn choose_wall(world: &World, pet: &mut Critter, surface: Surface) -> Option<(SurfaceId, f64)> {
    // Without a clip from a window top down to its side, walls start from the ground only.
    if surface.id != GROUND {
        return None;
    }
    let favor = pet.favor_window();
    let mut choice = None;
    let mut preferred = None;
    let mut eligible = 0.0;
    for wall in world.surfaces.iter().copied().filter(|s| !s.horizontal()) {
        if let Some(x) = pet.approach(world, surface, wall)
            && (x - pet.feet.x).abs() <= 440.0
        {
            let distance = (x - pet.feet.x).abs();
            if favor.is_some()
                && wall.id.window == favor
                && let Some((top, _, _)) = traversal_points(world, pet, wall)
                && pet.roomy_perch(world, top).is_some()
                && preferred.is_none_or(|(_, _, nearest)| distance < nearest)
            {
                preferred = Some((wall.id, x, distance));
            }
            eligible += 1.0;
            if pet.unit_random() * eligible < 1.0 {
                choice = Some((wall.id, x));
            }
        }
    }
    preferred.map(|(id, x, _)| (id, x)).or(choice)
}

fn start_climb(world: &World, pet: &mut Critter, id: SurfaceId) -> bool {
    if let Some(top_id) = pet.support()
        && top_id.edge == Edge::Top
        && top_id.window == id.window
        && top_id.window.is_some()
    {
        let Some(wall) = world
            .at(top_id, pet.feet)
            .and_then(|top| wall_at_descent_start(world, pet, top, id))
        else {
            return false;
        };
        if let Some(remaining) = pet.body.peek_seconds {
            pet.face(-wall_facing(id));
            pet.state = State::Peek {
                remaining,
                wall: id,
            };
        } else {
            start_descent(pet, wall);
        }
        return true;
    }
    let contact = pet.contact(world, id, pet.feet);
    if let Some(wall) = world.at(id, contact) {
        attach_to_wall(world, pet, wall);
        return true;
    }
    let Some(ground) = world.at(GROUND, pet.feet) else {
        return false;
    };
    let Some(wall) = world.surfaces.iter().copied().find(|wall| {
        wall.id == id
            && pet
                .approach(world, ground, *wall)
                .is_some_and(|x| (x - pet.feet.x).abs() < 1e-6)
    }) else {
        return false;
    };
    let rise = pet.feet.y - wall.end + 28.0;
    let velocity = Point::new(0.0, -(2.0 * GRAVITY * rise).sqrt());
    pet.state = State::Jump {
        velocity,
        wall: Some(id),
    };
    pet.attachment = None;
    true
}

fn attach_to_wall(world: &World, pet: &mut Critter, wall: Surface) {
    let facing = wall_facing(wall.id);
    pet.face(facing);
    pet.feet.x = wall.fixed - facing * pet.wall_gap(world);
    pet.attach(wall);
    pet.state = State::Climb(pet.climb_top(world, wall));
}

fn finish_climb(world: &World, pet: &mut Critter, wall: Surface) {
    if pet.feet.y >= wall.end - 1e-6 {
        if let Some(ground) = world.at(GROUND, pet.feet) {
            pet.attach(ground);
            pet.idle();
            return;
        }
    } else if pet.body.climb_top.is_some() {
        if traversal_points(world, pet, wall).is_some() {
            pet.state = State::Traverse {
                elapsed: 0.0,
                down: false,
            };
            return;
        }
    } else if let Some(velocity) = hop_onto_top(world, pet, wall) {
        pet.state = State::Jump {
            velocity,
            wall: None,
        };
        pet.attachment = None;
        return;
    }
    pet.attachment = None;
    pet.state = State::Fall(Point::new(-f64::from(pet.facing) * 145.0, 0.0));
}

fn traversal_points(
    world: &World,
    pet: &Critter,
    wall: Surface,
) -> Option<(Surface, Point, Point)> {
    let window = wall.id.window?;
    let side = wall_facing(wall.id);
    let corner = wall.point(wall.start);
    let top = world.at(
        SurfaceId {
            window: Some(window),
            edge: Edge::Top,
        },
        corner,
    )?;
    let base = Point::new(
        corner.x - side * pet.wall_gap(world),
        pet.climb_top(world, wall),
    );
    let landing = top.point(corner.x + side * pet.body.length * world.size);
    (base.y < wall.end && world.bounds.clamp(base) == base && top.contains(landing))
        .then_some((top, base, landing))
}

fn descent_start(world: &World, pet: &Critter, top: Surface, wall: Surface) -> Option<Point> {
    pet.body.climb_top?;
    if wall.horizontal() || wall.id.window != top.id.window {
        return None;
    }
    let (span, base, point) = traversal_points(world, pet, wall)?;
    (top.contains(point) && span.origin == top.origin && wall.end - base.y >= MIN_CLIMB)
        .then_some(point)
}

fn choose_descent(world: &World, pet: &Critter, top: Surface) -> Option<(SurfaceId, f64)> {
    top.id.window?;
    world
        .surfaces
        .iter()
        .filter_map(|&wall| descent_start(world, pet, top, wall).map(|point| (wall.id, point.x)))
        .min_by(|(_, a), (_, b)| (a - pet.feet.x).abs().total_cmp(&(b - pet.feet.x).abs()))
}

fn wall_at_descent_start(
    world: &World,
    pet: &Critter,
    top: Surface,
    id: SurfaceId,
) -> Option<Surface> {
    world.surfaces.iter().copied().find(|&wall| {
        wall.id == id
            && descent_start(world, pet, top, wall).is_some_and(|point| {
                (point.x - pet.feet.x).abs() < 1e-6 && (point.y - pet.feet.y).abs() < 1e-6
            })
    })
}

fn start_descent(pet: &mut Critter, wall: Surface) {
    pet.face(wall_facing(wall.id));
    pet.attach(wall);
    // Give the pose time to turn back toward the window before moving off its top.
    pet.state = State::Traverse {
        elapsed: -0.30,
        down: true,
    };
}

fn traverse(world: &World, pet: &mut Critter, wall: Surface, elapsed: f64, down: bool) {
    let (Some(path), Some((top, base, landing))) =
        (pet.body.climb_top, traversal_points(world, pet, wall))
    else {
        pet.attachment = None;
        pet.state = State::Fall(Point::default());
        return;
    };
    pet.feet = path.position(elapsed, down, base, landing);
    if elapsed < path.duration {
        pet.state = State::Traverse { elapsed, down };
    } else if down {
        pet.state = State::Descend { origin: base.y };
    } else {
        pet.attach(top);
        pet.idle();
    }
}

/// The hop from the top of a window side onto its top, landing a body length in from the
/// edge. None when the top there is covered or lacks headroom.
fn hop_onto_top(world: &World, pet: &Critter, wall: Surface) -> Option<Point> {
    let top = world.at(
        SurfaceId {
            window: Some(wall.id.window?),
            edge: Edge::Top,
        },
        Point::new(wall.fixed, wall.start),
    )?;
    let landing = top.point(wall.fixed + f64::from(pet.facing) * pet.body.length * world.size);
    if !top.contains(landing) {
        return None;
    }
    jump_velocity(world, pet.feet, landing, HOP_RISE * world.size)
}

/// Launch velocities for the jumps available from `origin`. From a window top they include
/// the ground a body length beyond either end, when the arc clears the window on its way down.
fn jumps(world: &World, pet: &Critter, origin: Surface) -> Vec<(Option<u32>, Point)> {
    let mut velocities = Vec::new();
    let length = pet.body.length * world.size;
    for surface in world.surfaces.iter().copied() {
        if !surface.horizontal() || surface.id == origin.id {
            continue;
        }
        let targets = if surface.id == GROUND {
            vec![origin.start - length, origin.end + length]
        } else {
            let inset = ((surface.end - surface.start) / 2.0).min(34.0);
            vec![pet.feet.x.clamp(surface.start + inset, surface.end - inset)]
        };
        for x in targets {
            let to = surface.point(x.clamp(surface.start, surface.end));
            let Some(velocity) = jump_velocity(world, pet.feet, to, JUMP_RISE) else {
                continue;
            };
            if surface.id == GROUND {
                // Where the arc falls back to the window top's height.
                let x = pet.feet.x + velocity.x * 2.0 * -velocity.y / GRAVITY;
                if (origin.start - 1.0..=origin.end + 1.0).contains(&x) {
                    continue;
                }
            }
            velocities.push((pet.roomy_perch(world, surface), velocity));
        }
    }
    velocities
}

fn choose_jump(world: &World, pet: &mut Critter, origin: Surface) -> Option<Point> {
    let velocities = jumps(world, pet, origin);
    if velocities.is_empty() {
        return None;
    }
    if let Some(window) = pet.favor_window()
        && let Some(&(_, velocity)) = velocities.iter().find(|(id, _)| *id == Some(window))
    {
        return Some(velocity);
    }
    let pick = (pet.unit_random() * velocities.len() as f64) as usize;
    Some(velocities[pick.min(velocities.len() - 1)].1)
}

fn jump_velocity(world: &World, from: Point, to: Point, rise: f64) -> Option<Point> {
    let higher = from.y.min(to.y);
    let apex = (higher - rise).max(world.bounds.top);
    if higher - apex < 14.0 {
        return None;
    }
    let up = (2.0 * (from.y - apex) / GRAVITY).sqrt();
    let down = (2.0 * (to.y - apex) / GRAVITY).sqrt();
    let vx = (to.x - from.x) / (up + down);
    let vy = -GRAVITY * up;
    (vx.abs() <= 385.0 && vy >= -790.0).then_some(Point::new(vx, vy))
}

fn fly(world: &World, pet: &mut Critter, mut velocity: Point, wall: Option<SurfaceId>, dt: f64) {
    let start = pet.feet;
    let next_x = start.x + velocity.x * dt;
    let next_y = start.y + (velocity.y + 0.5 * GRAVITY * dt) * dt;
    let mut y_speed = velocity.y + GRAVITY * dt;
    if let Some(id) = wall
        && velocity.y < 0.0
    {
        let contact = pet.contact(world, id, start);
        if let Some(wall) = world.surfaces.iter().copied().find(|wall| {
            wall.id == id
                && (wall.fixed - contact.x).abs() < 1e-6
                && next_y <= wall.end
                && start.y >= wall.end
        }) {
            pet.feet.y = wall.end;
            attach_to_wall(world, pet, wall);
            return;
        }
    }
    let mut landing = None;
    if y_speed >= 0.0 {
        for surface in world.surfaces.iter().copied().filter(|s| s.horizontal()) {
            if surface.fixed > next_y {
                continue;
            }
            // Solve the downward intersection even when this step includes the apex.
            let discriminant = velocity.y * velocity.y + 2.0 * GRAVITY * (surface.fixed - start.y);
            if discriminant < 0.0 {
                continue;
            }
            let time = (-velocity.y + discriminant.sqrt()) / GRAVITY;
            if time < 0.0 || time > dt + 1e-9 {
                continue;
            }
            let point = world
                .bounds
                .clamp(surface.point(start.x + velocity.x * time));
            if surface.contains(point) && landing.is_none_or(|(earliest, _, _)| time < earliest) {
                landing = Some((time, point, surface));
            }
        }
    }
    if let Some((_, point, surface)) = landing {
        pet.feet = point;
        pet.attach(surface);
        pet.tossed &= surface.id.window.is_some();
        pet.state = State::Land(0.62);
        return;
    }
    pet.feet = world.bounds.clamp(Point::new(next_x, next_y));
    if pet.feet.x != next_x {
        velocity.x = 0.0;
    }
    if next_y < world.bounds.top {
        y_speed = y_speed.max(0.0);
    }
    velocity.y = y_speed;
    pet.state = if matches!(pet.state, State::Jump { .. }) && y_speed < 0.0 {
        State::Jump { velocity, wall }
    } else {
        State::Fall(velocity)
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{Rect, Window};
    use std::collections::BTreeMap;

    const SCREEN: Rect = Rect {
        left: 0.0,
        top: 24.0,
        right: 1_440.0,
        bottom: 900.0,
    };
    const FRAME: f64 = 1.0 / 60.0;
    // Naiwa's measurements at medium size, as loaded from its climb clip and pet.toml.
    const NAIWA: Body = Body {
        walk_speed: 42.0,
        climb_speed: 95.8,
        wall_gap: 52.9,
        grip_reach: 130.4,
        length: 101.4,
        climb_top: None,
        lie_seconds: Some(1.75),
        poke_seconds: None,
        peek_seconds: None,
        can_think: true,
    };

    fn left_side(window: Window) -> SurfaceId {
        SurfaceId {
            window: Some(window.id),
            edge: Edge::Left,
        }
    }

    fn top_of(window: Window) -> SurfaceId {
        SurfaceId {
            window: Some(window.id),
            edge: Edge::Top,
        }
    }

    fn naiwa(world: &World) -> Critter {
        let mut pet = Critter::new(world, 42);
        pet.body = NAIWA;
        pet
    }

    #[test]
    fn authored_traverse_reaches_both_supports_and_can_reverse() {
        let body = Body {
            peek_seconds: None,
            ..crate::model::Asset::load(None).unwrap().pet.body
        };
        let window = Window {
            id: 7,
            rect: Rect::from_origin_size(Point::new(450.0, 400.0), Point::new(330.0, 500.0)),
        };
        let world = World::new(SCREEN, &[window]);
        for edge in [Edge::Left, Edge::Right] {
            let id = SurfaceId {
                window: Some(window.id),
                edge,
            };
            let wall = *world
                .surfaces
                .iter()
                .find(|surface| surface.id == id)
                .unwrap();
            let mut pet = Critter::new(&world, 42);
            pet.body = body;
            let (top, base, landing) = traversal_points(&world, &pet, wall).unwrap();
            pet.feet = base;
            attach_to_wall(&world, &mut pet, wall);
            pet = step(&world, pet, 0.0, Input::Free);
            assert!(matches!(pet.state, State::Traverse { down: false, .. }));
            assert_eq!(pet.feet, base);
            for _ in 0..60 {
                pet = step(&world, pet, FRAME, Input::Free);
            }
            assert_eq!(pet.support(), Some(top.id));
            assert_eq!(pet.feet, landing);
            assert_eq!(choose_descent(&world, &pet, top), Some((id, landing.x)));
            assert!(start_climb(&world, &mut pet, id));
            for _ in 0..78 {
                pet = step(&world, pet, FRAME, Input::Free);
            }
            assert!(matches!(pet.state, State::Descend { .. }));
            assert_eq!(pet.support(), Some(id));
            assert!((pet.feet.x - base.x).hypot(pet.feet.y - base.y) < 1.0);
            for _ in 0..480 {
                if pet.support() == Some(GROUND) {
                    break;
                }
                pet = step(&world, pet, FRAME, Input::Free);
            }
            assert_eq!(pet.support(), Some(GROUND));
        }
    }

    #[test]
    fn authored_traverse_tracks_a_moving_corner_and_detaches_when_occluded() {
        let window = Window {
            id: 8,
            rect: Rect::from_origin_size(Point::new(500.0, 430.0), Point::new(330.0, 470.0)),
        };
        let world = World::new(SCREEN, &[window]);
        let wall = world
            .surfaces
            .iter()
            .copied()
            .find(|s| s.id == left_side(window))
            .unwrap();
        let mut pet = Critter::new(&world, 42);
        pet.body = crate::model::Asset::load(None).unwrap().pet.body;
        pet.feet = traversal_points(&world, &pet, wall).unwrap().1;
        attach_to_wall(&world, &mut pet, wall);
        pet = step(&world, pet, 0.0, Input::Free);
        for _ in 0..40 {
            pet = step(&world, pet, FRAME, Input::Free);
        }
        let shift = Point::new(15.0, -8.0);
        let moved = Window {
            rect: Rect::from_origin_size(Point::new(515.0, 422.0), Point::new(330.0, 470.0)),
            ..window
        };
        let moved_world = World::new(SCREEN, &[moved]);
        let carried = step(&moved_world, pet, 0.0, Input::Free);
        assert!((carried.feet.x - pet.feet.x - shift.x).abs() < 1e-6);
        assert!((carried.feet.y - pet.feet.y - shift.y).abs() < 1e-6);
        let cover = Window {
            id: 9,
            rect: moved.rect,
        };
        let covered = World::new(SCREEN, &[cover, moved]);
        let falling = step(&covered, carried, FRAME, Input::Free);
        assert_eq!(falling.support(), None);
        assert!(matches!(falling.state, State::Fall(_)));
    }

    const PEEK_WINDOW: Window = Window {
        id: 27,
        rect: Rect {
            left: 400.0,
            top: 400.0,
            right: 850.0,
            bottom: SCREEN.bottom,
        },
    };

    fn walking_to_corner(world: &World, edge: Edge) -> (Critter, SurfaceId, Point) {
        let corner = SurfaceId {
            window: Some(PEEK_WINDOW.id),
            edge,
        };
        let mut pet = Critter::new(world, 42);
        pet.body = Body {
            peek_seconds: Some(0.8),
            ..crate::model::Asset::load(None).unwrap().pet.body
        };
        let wall = world
            .surfaces
            .iter()
            .find(|wall| wall.id == corner)
            .unwrap();
        let (top, _, point) = traversal_points(world, &pet, *wall).unwrap();
        pet.feet = point + Point::new(wall_facing(corner) * 1.0, 0.0);
        pet.attach(top);
        assert_eq!(choose_descent(world, &pet, top), Some((corner, point.x)));
        pet.state = State::Walk {
            target: point.x,
            wall: Some(corner),
        };
        (pet, corner, point)
    }

    #[test]
    fn peeks_once_at_each_real_corner_then_descends_at_all_sizes() {
        for size in [0.75, 1.0, 1.25] {
            let world = World::with_size(SCREEN, &[PEEK_WINDOW], size, 140.0);
            for edge in [Edge::Left, Edge::Right] {
                let (mut pet, corner, point) = walking_to_corner(&world, edge);
                pet = step(&world, pet, 0.05, Input::Free);
                let mut frames = 0;
                while let State::Peek { wall, .. } = pet.state {
                    assert_eq!(wall, corner);
                    assert_eq!(pet.support(), Some(top_of(PEEK_WINDOW)));
                    assert_eq!(pet.feet, point);
                    assert_eq!(f64::from(pet.facing), -wall_facing(corner));
                    assert_eq!(pet.state.shadow(), 1.0);
                    frames += 1;
                    assert!(frames <= 49);
                    pet = step(&world, pet, FRAME, Input::Free);
                }
                assert!((48..=49).contains(&frames));
                assert!(matches!(pet.state, State::Traverse { down: true, .. }));
                assert_eq!(pet.support(), Some(corner));
                assert_eq!(pet.feet, point);
                assert_eq!(f64::from(pet.facing), wall_facing(corner));
                for _ in 0..720 {
                    assert!(!matches!(pet.state, State::Peek { .. }));
                    if pet.support() == Some(GROUND) {
                        break;
                    }
                    pet = step(&world, pet, FRAME, Input::Free);
                }
                assert_eq!(pet.support(), Some(GROUND));
            }
        }
    }

    #[test]
    fn peek_follows_its_window_but_cancels_if_the_corner_no_longer_connects() {
        let original = World::new(SCREEN, &[PEEK_WINDOW]);
        let (pet, _, point) = walking_to_corner(&original, Edge::Left);
        let pet = step(&original, pet, 0.05, Input::Free);
        assert!(matches!(pet.state, State::Peek { .. }));
        let shift = Point::new(12.0, -8.0);
        let moved = Window {
            rect: Rect {
                left: PEEK_WINDOW.rect.left + shift.x,
                top: PEEK_WINDOW.rect.top + shift.y,
                right: PEEK_WINDOW.rect.right + shift.x,
                bottom: PEEK_WINDOW.rect.bottom + shift.y,
            },
            ..PEEK_WINDOW
        };
        let moved_world = World::new(SCREEN, &[moved]);
        let carried = step(&moved_world, pet, FRAME, Input::Free);
        assert_eq!(carried.feet, point + shift);
        assert!(matches!(carried.state, State::Peek { .. }));

        // Split the top between the stance and the corner, preserving both the original
        // side and the bit of top the pet is on. The detached top span is not a corner.
        let cover = Window {
            id: 28,
            rect: Rect::from_origin_size(
                Point::new(moved.rect.left + 32.0, moved.rect.top - 20.0),
                Point::new(30.0, 55.0),
            ),
        };
        let split_world = World::new(SCREEN, &[cover, moved]);
        let on_top = step(&split_world, carried, FRAME, Input::Free);
        assert_eq!(on_top.support(), Some(top_of(moved)));
        assert_eq!(on_top.feet, carried.feet);
        assert!(matches!(on_top.state, State::Idle(_)));

        let covered = World::new(
            SCREEN,
            &[
                Window {
                    rect: Rect {
                        top: moved.rect.top - 20.0,
                        ..moved.rect
                    },
                    ..cover
                },
                moved,
            ],
        );
        let empty = World::new(SCREEN, &[]);
        for world in [&covered, &empty] {
            let falling = step(world, carried, FRAME, Input::Free);
            assert!(matches!(falling.state, State::Fall(_)));
            assert_eq!(falling.support(), None);
        }
    }

    #[test]
    fn clipping_and_interruptions_do_not_start_or_resume_a_peek() {
        let world = World::new(SCREEN, &[PEEK_WINDOW]);
        let (walking, corner, _) = walking_to_corner(&world, Edge::Left);
        let cut_screen = Rect {
            left: 350.0,
            ..SCREEN
        };
        let clipped = World::new(cut_screen, &[PEEK_WINDOW]);
        assert!(!clipped.surfaces.iter().any(|span| span.id == corner));
        let stopped = step(&clipped, walking, 0.05, Input::Free);
        assert!(matches!(stopped.state, State::Idle(_)));
        assert_eq!(stopped.support(), Some(top_of(PEEK_WINDOW)));

        let original_behavior = step(
            &world,
            Critter {
                body: Body {
                    peek_seconds: None,
                    ..walking.body
                },
                ..walking
            },
            0.05,
            Input::Free,
        );
        assert!(matches!(
            original_behavior.state,
            State::Traverse { down: true, .. }
        ));
        assert_eq!(original_behavior.support(), Some(corner));

        let peeking = step(&world, walking, 0.05, Input::Free);
        assert!(matches!(peeking.state, State::Peek { .. }));
        for activity in [Activity::Stay, Activity::Follow] {
            let changed =
                step_with_activity(&world, peeking, FRAME, Input::Free, activity, peeking.feet);
            assert_eq!(changed.support(), Some(top_of(PEEK_WINDOW)));
            assert!(!matches!(
                changed.state,
                State::Peek { .. } | State::Traverse { .. }
            ));
        }
        let grabbed = step(&world, peeking, FRAME, Input::Hold(peeking.feet));
        assert!(matches!(grabbed.state, State::Held));
        assert_eq!(grabbed.support(), None);
        let poked = step(&world, peeking, FRAME, Input::Poke(peeking.feet.x));
        assert!(matches!(poked.state, State::Poke(_)));
        assert_eq!(poked.support(), Some(top_of(PEEK_WINDOW)));
    }

    #[test]
    fn following_a_cursor_on_the_next_display_reaches_the_edge() {
        let world = World::new(SCREEN, &[]);
        let mut pet = Critter::new(&world, 42);
        let cursor = Point::new(SCREEN.right + 100.0, SCREEN.bottom);
        for _ in 0..600 {
            pet = step_with_activity(
                &world,
                pet,
                1.0 / 60.0,
                Input::Free,
                Activity::Follow,
                cursor,
            );
        }
        assert_eq!(pet.feet.x, world.bounds.right);
        assert_eq!(pet.support(), Some(GROUND));
    }

    #[test]
    fn stay_put_keeps_the_ground_position_and_allows_a_released_pet_to_land() {
        let world = World::new(SCREEN, &[]);
        let mut pet = Critter::new(&world, 42);
        let start = pet.feet;
        let cursor = Point::default();
        for _ in 0..600 {
            pet = step_with_activity(&world, pet, 1.0 / 60.0, Input::Free, Activity::Stay, cursor);
        }
        assert_eq!(pet.feet, start);
        assert!(matches!(pet.state, State::Sit(_)));
        pet = step_with_activity(
            &world,
            pet,
            0.0,
            Input::Release {
                feet: start - Point::new(0.0, 100.0),
                velocity: Point::default(),
            },
            Activity::Stay,
            cursor,
        );
        for _ in 0..180 {
            pet = step_with_activity(&world, pet, 1.0 / 60.0, Input::Free, Activity::Stay, cursor);
        }
        assert_eq!(pet.feet, start);
        assert_eq!(pet.support(), Some(GROUND));
    }

    #[test]
    fn falling_and_throwing_land_on_ground() {
        let world = World::new(SCREEN, &[]);
        let mut pet = Critter::new(&world, 42);
        let pickup = Point::new(420.0, 430.0);
        pet = step(&world, pet, FRAME, Input::Hold(pickup));
        assert_eq!(pet.feet, pickup);
        assert!(matches!(pet.state, State::Held));
        for vx in [0.0, 480.0] {
            let mut released = step(
                &world,
                pet,
                FRAME,
                Input::Release {
                    feet: pickup,
                    velocity: Point::new(vx, if vx > 0.0 { -230.0 } else { 0.0 }),
                },
            );
            for _ in 0..120 {
                released = step(&world, released, FRAME, Input::Free);
                if matches!(released.state, State::Land(_)) {
                    break;
                }
            }
            assert_eq!(released.support(), Some(GROUND));
            assert_eq!(released.feet.y, SCREEN.bottom);
            if vx > 0.0 {
                assert!(released.feet.x > pickup.x + 300.0);
            } else {
                assert_eq!(released.feet.x, pickup.x);
            }
        }
    }

    #[test]
    fn a_poke_needs_a_clip_and_a_horizontal_support() {
        let world = World::new(SCREEN, &[]);
        let mut pet = naiwa(&world);
        let start = pet.feet;
        let poke = Input::Poke(start.x - 20.0);
        pet = step(&world, pet, FRAME, poke);
        assert!(matches!(pet.state, State::Idle(_)));

        pet.body.poke_seconds = Some(0.8);
        pet = step(&world, pet, FRAME, poke);
        assert!(matches!(pet.state, State::Poke(seconds) if seconds == 0.8));
        assert_eq!(pet.feet, start);
        assert_eq!(pet.support(), Some(GROUND));

        pet.relocate(&world, start - Point::new(0.0, 150.0), false);
        pet = step(&world, pet, FRAME, poke);
        assert!(matches!(pet.state, State::Fall(_)));
    }

    #[test]
    fn only_a_user_toss_that_lands_on_a_window_gets_a_proud_sit() {
        let window = Window {
            id: 7,
            rect: Rect::from_origin_size(Point::new(450.0, 570.0), Point::new(300.0, 250.0)),
        };
        let world = World::new(SCREEN, &[window]);
        for (feet, tossed, expected) in [
            (Point::new(550.0, 430.0), true, top_of(window)),
            (Point::new(260.0, 430.0), true, GROUND),
            (Point::new(550.0, 430.0), false, top_of(window)),
        ] {
            let mut pet = naiwa(&world);
            let velocity = Point::new(110.0, -50.0);
            if tossed {
                pet = step(&world, pet, 0.0, Input::Hold(feet));
                pet = step(&world, pet, 0.0, Input::Release { feet, velocity });
            } else {
                pet.relocate(&world, feet, false);
                pet.state = State::Jump {
                    velocity,
                    wall: None,
                };
            }
            let mut saw_landing = false;
            let mut saw_proud = false;
            for _ in 0..120 {
                pet = step(&world, pet, FRAME, Input::Free);
                if matches!(pet.state, State::Land(_)) {
                    assert_eq!(pet.support(), Some(expected));
                    saw_landing = true;
                }
                if matches!(pet.state, State::Proud(_)) {
                    assert!(saw_landing);
                    assert_eq!(pet.support(), Some(expected));
                    assert!(pet.state.holds_final_pose());
                    saw_proud = true;
                }
            }
            assert!(saw_landing);
            assert_eq!(saw_proud, tossed && expected != GROUND);
        }
    }

    #[test]
    fn losing_the_first_landing_or_picking_up_again_cancels_the_toss_reward() {
        let upper = Window {
            id: 7,
            rect: Rect::from_origin_size(Point::new(450.0, 510.0), Point::new(300.0, 260.0)),
        };
        let lower = Window {
            id: 8,
            rect: Rect::from_origin_size(Point::new(440.0, 705.0), Point::new(320.0, 130.0)),
        };
        let world = World::new(SCREEN, &[upper, lower]);
        let feet = Point::new(600.0, 330.0);
        let mut pet = step(
            &world,
            naiwa(&world),
            0.0,
            Input::Release {
                feet,
                velocity: Point::default(),
            },
        );
        let held = step(&world, pet, FRAME, Input::Hold(feet));
        assert!(matches!(held.state, State::Held) && !held.tossed);
        for _ in 0..80 {
            if matches!(pet.state, State::Land(_)) {
                break;
            }
            pet = step(&world, pet, FRAME, Input::Free);
        }
        assert!(matches!(pet.state, State::Land(_)));
        assert_eq!(pet.support(), Some(top_of(upper)));
        let cover = Window {
            id: 9,
            rect: upper.rect,
        };
        let moved = Window {
            rect: Rect::from_origin_size(Point::new(710.0, 510.0), Point::new(300.0, 260.0)),
            ..upper
        };
        for windows in [vec![lower], vec![cover, upper, lower], vec![moved, lower]] {
            let changed = World::new(SCREEN, &windows);
            let mut falling = step(&changed, pet, FRAME, Input::Free);
            assert!(!falling.tossed && falling.support() != Some(top_of(upper)));
            // A cover at exactly the same height can catch the pet immediately.
            assert!(matches!(falling.state, State::Fall(_) | State::Land(_)));
            for _ in 0..100 {
                falling = step(&changed, falling, FRAME, Input::Free);
                assert!(!matches!(falling.state, State::Proud(_)));
            }
        }
    }

    #[test]
    fn favorite_biases_reachable_climbs_and_jumps_without_excluding_other_windows() {
        let home = Window {
            id: 7,
            rect: Rect::from_origin_size(Point::new(370.0, 520.0), Point::new(310.0, 390.0)),
        };
        let other = Window {
            id: 8,
            rect: Rect::from_origin_size(Point::new(760.0, 520.0), Point::new(310.0, 390.0)),
        };
        let world = World::new(SCREEN, &[home, other]);
        let jumping = World::new(
            SCREEN,
            &[
                Window {
                    rect: Rect {
                        top: 730.0,
                        ..home.rect
                    },
                    ..home
                },
                Window {
                    rect: Rect {
                        top: 740.0,
                        ..other.rect
                    },
                    ..other
                },
            ],
        );
        let mut climb_visits = [0; 2];
        let mut jump_visits = [0; 2];
        for seed in 0..256 {
            for (index, favorite) in [None, Some(home.id)].into_iter().enumerate() {
                let mut pet = naiwa(&world);
                pet.favorite_window = favorite;
                pet.random = seed;
                let ground = world.at(GROUND, pet.feet).unwrap();
                let (wall, _) = choose_wall(&world, &mut pet, ground).unwrap();
                climb_visits[index] += usize::from(wall.window == Some(home.id));

                pet.random = seed;
                let ground = jumping.at(GROUND, pet.feet).unwrap();
                let velocity = choose_jump(&jumping, &mut pet, ground).unwrap();
                let intended = jumps(&jumping, &pet, ground)
                    .into_iter()
                    .find(|(_, candidate)| *candidate == velocity)
                    .unwrap()
                    .0;
                jump_visits[index] += usize::from(intended == Some(home.id));
            }
        }
        for [unbiased, favored] in [climb_visits, jump_visits] {
            assert!(
                favored > unbiased + 40 && favored < 256,
                "{unbiased} -> {favored}"
            );
        }

        let hidden = World::new(SCREEN, &[other]);
        let mut pet = naiwa(&hidden);
        pet.favorite_window = Some(home.id);
        let ground = hidden.at(GROUND, pet.feet).unwrap();
        assert_eq!(
            choose_wall(&hidden, &mut pet, ground).unwrap().0.window,
            Some(other.id)
        );
        choose_activity(&hidden, &mut pet, ground);
        assert_eq!(pet.favorite_window, None);
    }

    #[test]
    fn loses_the_favorite_perch_then_looks_back_once_only_in_free_activity() {
        let home = Window {
            id: 7,
            rect: Rect::from_origin_size(Point::new(400.0, 510.0), Point::new(320.0, 250.0)),
        };
        let with_perch = World::new(SCREEN, &[home]);
        let empty = World::new(SCREEN, &[]);
        let mut perched = naiwa(&with_perch);
        perched.feet = Point::new(550.0, home.rect.top);
        let top = with_perch.at(top_of(home), perched.feet).unwrap();
        perched.attach(top);
        choose_activity(&with_perch, &mut perched, top);
        assert_eq!(perched.favorite_window, Some(home.id));
        perched.state = State::Idle(4.0);

        for (activity, paused) in [
            (Activity::Free, false),
            (Activity::Free, true),
            (Activity::Stay, false),
            (Activity::Follow, false),
        ] {
            let cursor = Point::new(700.0, SCREEN.bottom);
            let mut pet = step_with_activity(&empty, perched, FRAME, Input::Free, activity, cursor);
            assert!(matches!(pet.state, State::Fall(_)));
            if paused {
                pet.cancel_look();
            }
            let mut looks = 0;
            let mut looking = false;
            for _ in 0..240 {
                pet = step_with_activity(&empty, pet, FRAME, Input::Free, activity, cursor);
                let next = matches!(pet.state, State::Look(_));
                if next {
                    assert_eq!(pet.support(), Some(GROUND));
                    assert_eq!(pet.feet.y, SCREEN.bottom);
                    looks += usize::from(!looking);
                }
                looking = next;
            }
            assert_eq!(looks, usize::from(activity == Activity::Free && !paused));
        }
    }

    #[test]
    fn walks_inward_from_either_edge_of_an_empty_desktop() {
        let world = World::new(SCREEN, &[]);
        for (x, direction) in [(world.bounds.left, 1.0), (world.bounds.right, -1.0)] {
            let mut pet = naiwa(&world);
            pet.feet.x = x;
            let ground = world.at(GROUND, pet.feet).unwrap();
            choose_activity(&world, &mut pet, ground);
            assert!(matches!(pet.state, State::Walk { target, wall: None }
                if (target - x) * direction > 0.0));
        }
    }

    #[test]
    fn seeded_ten_minute_simulation_stays_inside_and_keeps_changing_behavior() {
        let world = World::new(SCREEN, &[]);
        let mut pet = naiwa(&world);
        let mut visits = BTreeMap::new();
        let mut uninterrupted = 0;
        let mut moving = 0;
        for _ in 0..36_000 {
            let previous = pet;
            pet = step(&world, pet, FRAME, Input::Free);
            assert_eq!(world.bounds.clamp(pet.feet), pet.feet);
            assert_eq!(pet.support(), Some(GROUND), "{:?}", pet.state);
            moving += usize::from(pet.feet != previous.feet);
            if pet.state.holds_final_pose() {
                assert_eq!(pet.feet, previous.feet);
            }
            if previous.state.name() == pet.state.name() {
                uninterrupted += 1;
                assert!(uninterrupted < 25 * 60, "stuck in {}", pet.state.name());
            } else {
                uninterrupted = 0;
                *visits.entry(pet.state.name()).or_insert(0) += 1;
            }
        }
        assert!((1_800..12_000).contains(&moving), "{moving} moving frames");
        for name in ["idle", "walk", "sit", "lie", "think"] {
            assert!(visits.contains_key(name), "{name}: {visits:?}");
        }
    }

    #[test]
    fn reclining_requires_a_clip_and_ground_clearance() {
        let window = Window {
            id: 1,
            rect: Rect::from_origin_size(Point::new(450.0, 400.0), Point::new(450.0, 500.0)),
        };
        let world = World::new(SCREEN, &[window]);
        let mut pet = naiwa(&world);
        let ground = world.at(GROUND, pet.feet).unwrap();
        let top = world
            .at(top_of(window), Point::new(pet.feet.x, window.rect.top))
            .unwrap();
        let seed = (0..100)
            .find(|seed| {
                let mut candidate = pet;
                candidate.random = *seed;
                candidate.unit_random() >= 0.91
            })
            .unwrap();

        for (surface, x, can_lie, expected) in [
            (ground, pet.feet.x, true, "lie"),
            (ground, ground.start, true, "sit"),
            (top, pet.feet.x, true, "sit"),
            (ground, pet.feet.x, false, "sit"),
        ] {
            pet.feet = surface.point(x);
            pet.attach(surface);
            pet.random = seed;
            pet.body.lie_seconds = can_lie.then_some(1.75);
            choose_activity(&world, &mut pet, surface);
            assert_eq!(pet.state.name(), expected);
        }
    }

    #[test]
    fn supports_follow_window_translation_and_detach_when_lost_or_too_fast() {
        let mut platform = Window {
            id: 10,
            rect: Rect::from_origin_size(Point::new(400.0, 645.0), Point::new(250.0, 250.0)),
        };
        let world = World::new(SCREEN, &[platform]);
        let mut pet = Critter::new(&world, 42);
        let top = top_of(platform);
        pet.feet = Point::new(520.0, 645.0);
        pet.attach(world.at(top, pet.feet).unwrap());
        platform.rect.left += 22.0;
        platform.rect.right += 22.0;
        platform.rect.top += 10.0;
        platform.rect.bottom += 10.0;
        let moved = step(&World::new(SCREEN, &[platform]), pet, FRAME, Input::Free);
        assert_eq!(moved.feet, Point::new(542.0, 655.0));
        assert_eq!(moved.support(), Some(top));

        let cover = Window {
            id: 11,
            rect: Rect::from_origin_size(Point::new(500.0, 590.0), Point::new(180.0, 285.0)),
        };
        let fast = Window {
            id: 10,
            rect: Rect {
                left: platform.rect.left + 260.0,
                right: platform.rect.right + 260.0,
                ..platform.rect
            },
        };
        for windows in [vec![], vec![cover, platform], vec![fast]] {
            let falling = step(&World::new(SCREEN, &windows), moved, FRAME, Input::Free);
            assert!(matches!(falling.state, State::Fall(_)));
            assert!(falling.feet.y > moved.feet.y);
            assert!(falling.support().is_none());
        }
    }

    #[test]
    fn a_climber_beside_a_moving_window_follows_it_with_the_same_gap() {
        let mut window = Window {
            id: 12,
            rect: Rect::from_origin_size(Point::new(400.0, 300.0), Point::new(245.0, 650.0)),
        };
        let world = World::new(SCREEN, &[window]);
        let mut pet = naiwa(&world);
        pet.feet.x = window.rect.left - NAIWA.wall_gap;
        assert!(start_climb(&world, &mut pet, left_side(window)));
        assert!(matches!(pet.state, State::Climb(_)));
        window.rect.left += 30.0;
        window.rect.right += 30.0;
        let moved = step(&World::new(SCREEN, &[window]), pet, FRAME, Input::Free);
        assert_eq!(moved.support(), Some(left_side(window)));
        assert!((window.rect.left - moved.feet.x - NAIWA.wall_gap).abs() < 1e-9);
    }

    #[test]
    fn climbing_faces_the_wall_side_on_and_keeps_the_body_outside_it() {
        let window = Window {
            id: 12,
            rect: Rect::from_origin_size(Point::new(400.0, 300.0), Point::new(245.0, 650.0)),
        };
        let world = World::new(SCREEN, &[window]);
        for edge in [Edge::Left, Edge::Right] {
            let id = SurfaceId {
                window: Some(window.id),
                edge,
            };
            let wall = world
                .surfaces
                .iter()
                .copied()
                .find(|surface| surface.id == id)
                .unwrap();
            let mut pet = naiwa(&world);
            pet.feet = Point::new(wall.fixed, wall.end);
            attach_to_wall(&world, &mut pet, wall);
            let yaw = pet.yaw(1.0);
            assert_eq!(yaw.abs(), FRAC_PI_2, "{id:?}");
            // The model's face (+Z) projects onto screen x as sin(yaw).
            let toward_wall = (wall.fixed - pet.feet.x).signum();
            assert_eq!(f64::from(yaw.sin()), toward_wall, "{id:?}");
            assert!((wall.fixed - pet.feet.x).abs() - NAIWA.wall_gap < 1e-9);
            assert_eq!(world.bounds.clamp(pet.feet), pet.feet);
            // Windows are climbed from outside: the body stays off their contents.
            assert!(pet.feet.x < window.rect.left || pet.feet.x > window.rect.right);
        }
    }

    fn frame_speed(state: State, body: Body) -> f64 {
        match state {
            State::Walk { .. } => body.walk_speed,
            State::Climb(_) => body.climb_speed,
            State::Jump { velocity, .. } | State::Fall(velocity) => {
                velocity.x.hypot(velocity.y) + GRAVITY * FRAME
            }
            _ => 0.0,
        }
    }

    /// Steps until `done`, checking that no frame moves further than the faster of the two
    /// states around it moves in a frame.
    fn run_continuously(
        world: &World,
        mut pet: Critter,
        frames: usize,
        done: impl Fn(&Critter) -> bool,
    ) -> (Critter, Vec<&'static str>) {
        let mut states = vec![pet.state.name()];
        for _ in 0..frames {
            let next = step(world, pet, FRAME, Input::Free);
            let moved = next.feet - pet.feet;
            let limit = frame_speed(pet.state, pet.body).max(frame_speed(next.state, next.body));
            assert!(
                moved.x.hypot(moved.y) <= limit * FRAME + 1e-9,
                "{} -> {} moved {moved:?}",
                pet.state.name(),
                next.state.name()
            );
            if states.last() != Some(&next.state.name()) {
                states.push(next.state.name());
            }
            pet = next;
            if done(&pet) {
                return (pet, states);
            }
        }
        panic!("did not finish: {states:?}");
    }

    #[test]
    fn walking_up_to_a_wall_climbing_and_hopping_onto_the_top_are_continuous() {
        let window = Window {
            id: 12,
            rect: Rect::from_origin_size(Point::new(400.0, 520.0), Point::new(245.0, 430.0)),
        };
        let world = World::new(SCREEN, &[window]);
        let mut pet = naiwa(&world);
        pet.feet.x = 250.0;
        let ground = world.at(GROUND, pet.feet).unwrap();
        let wall = world
            .surfaces
            .iter()
            .copied()
            .find(|surface| surface.id == left_side(window))
            .unwrap();
        let approach = pet.approach(&world, ground, wall).unwrap();
        assert_eq!(approach, window.rect.left - NAIWA.wall_gap);
        pet.state = State::Walk {
            target: approach,
            wall: Some(wall.id),
        };
        let (pet, states) = run_continuously(&world, pet, 2_000, |pet| {
            matches!(pet.state, State::Land(_))
        });
        assert_eq!(states, ["walk", "climb", "jump", "fall", "land"]);
        assert_eq!(pet.support(), Some(top_of(window)));
        assert_eq!(pet.feet.y, window.rect.top);
        assert!(pet.feet.x >= window.rect.left + NAIWA.length - 1e-6);
    }

    #[test]
    fn the_climb_ends_when_the_hands_reach_the_top() {
        let window = Window {
            id: 12,
            rect: Rect::from_origin_size(Point::new(400.0, 520.0), Point::new(245.0, 430.0)),
        };
        let world = World::new(SCREEN, &[window]);
        let mut pet = naiwa(&world);
        pet.feet = Point::new(window.rect.left - NAIWA.wall_gap, SCREEN.bottom);
        assert!(start_climb(&world, &mut pet, left_side(window)));
        let mut highest = pet.feet.y;
        while matches!(pet.state, State::Climb(_)) {
            pet = step(&world, pet, FRAME, Input::Free);
            highest = highest.min(pet.feet.y);
        }
        assert!((highest - (window.rect.top + NAIWA.grip_reach)).abs() < 1e-9);
        assert!(matches!(pet.state, State::Jump { .. }));
    }

    #[test]
    fn jumping_up_to_a_wall_attaches_at_the_wall_gap() {
        let window = Window {
            id: 12,
            rect: Rect::from_origin_size(Point::new(400.0, 300.0), Point::new(245.0, 490.0)),
        };
        let world = World::new(SCREEN, &[window]);
        let mut pet = naiwa(&world);
        pet.feet.x = window.rect.left - NAIWA.wall_gap;
        assert!(start_climb(&world, &mut pet, left_side(window)));
        assert!(matches!(pet.state, State::Jump {wall: Some(id), ..} if id == left_side(window)));
        let (pet, states) = run_continuously(&world, pet, 2_000, |pet| {
            matches!(pet.state, State::Land(_))
        });
        assert_eq!(states, ["jump", "climb", "jump", "fall", "land"]);
        assert_eq!(pet.support(), Some(top_of(window)));
        assert!(pet.feet.x >= window.rect.left + NAIWA.length - 1e-6);
    }

    #[test]
    fn a_covered_or_crowded_top_drops_the_climber_outward() {
        let window = Window {
            id: 12,
            rect: Rect::from_origin_size(Point::new(400.0, 520.0), Point::new(245.0, 430.0)),
        };
        // Covers the corner of the top; leaves a strip narrower than a body length.
        let cover = Window {
            id: 13,
            rect: Rect::from_origin_size(Point::new(380.0, 380.0), Point::new(80.0, 150.0)),
        };
        // Sits just above the top's left end, so there is no headroom to stand there.
        let crowd = Window {
            id: 14,
            rect: Rect::from_origin_size(Point::new(360.0, 400.0), Point::new(150.0, 100.0)),
        };
        for front in [cover, crowd] {
            let world = World::new(SCREEN, &[front, window]);
            let mut pet = naiwa(&world);
            pet.feet = Point::new(window.rect.left - NAIWA.wall_gap, SCREEN.bottom);
            if !start_climb(&world, &mut pet, left_side(window)) {
                // The cover also clips the side short enough that it is not climbed at all.
                assert_eq!(front.id, cover.id);
                continue;
            }
            while matches!(pet.state, State::Climb(_)) {
                pet = step(&world, pet, FRAME, Input::Free);
            }
            assert!(
                matches!(pet.state, State::Fall(v) if v.x < 0.0),
                "{:?}",
                pet.state
            );
            assert!(pet.support().is_none());
        }
    }

    #[test]
    fn jumps_from_a_window_top_reach_another_window_or_the_ground_but_never_return() {
        let first = Window {
            id: 10,
            rect: Rect::from_origin_size(Point::new(220.0, 710.0), Point::new(250.0, 180.0)),
        };
        let second = Window {
            id: 11,
            rect: Rect::from_origin_size(Point::new(550.0, 650.0), Point::new(220.0, 190.0)),
        };
        let world = World::new(SCREEN, &[first, second]);
        let mut landed = BTreeMap::new();
        for x in [240.0, 345.0, 425.0] {
            let mut pet = naiwa(&world);
            pet.feet = Point::new(x, first.rect.top);
            pet.attach(world.at(top_of(first), pet.feet).unwrap());
            let origin = world.at(top_of(first), pet.feet).unwrap();
            for (_, velocity) in jumps(&world, &pet, origin) {
                let mut jumper = pet;
                jumper.attachment = None;
                jumper.state = State::Jump {
                    velocity,
                    wall: None,
                };
                for _ in 0..180 {
                    jumper = step(&world, jumper, FRAME, Input::Free);
                    if matches!(jumper.state, State::Land(_)) {
                        break;
                    }
                }
                let support = jumper.support().expect("landed");
                assert_ne!(support, top_of(first));
                *landed.entry(support.window).or_insert(0) += 1;
            }
        }
        assert!(landed.contains_key(&Some(second.id)), "{landed:?}");
        assert!(landed.contains_key(&None), "{landed:?}");
    }

    #[test]
    fn shadow_shows_only_on_horizontal_supports_and_fades_in_a_short_time() {
        let grounded = [
            State::Idle(1.0),
            State::Walk {
                target: 0.0,
                wall: None,
            },
            State::Sit(1.0),
            State::Lie(1.0),
            State::Rise(1.0),
            State::Think(1.0),
            State::Land(0.5),
        ];
        let airborne = [
            State::Climb(0.0),
            State::Jump {
                velocity: Point::default(),
                wall: None,
            },
            State::Fall(Point::default()),
            State::Held,
        ];
        for state in airborne {
            let mut opacity = 1.0;
            // 0.15 seconds is nine frames at 60 Hz: still visible after eight, gone after nine.
            for _ in 0..8 {
                opacity = fade_shadow(opacity, state, FRAME);
                assert!(opacity > 0.0, "{state:?} faded too fast");
            }
            opacity = fade_shadow(opacity, state, FRAME);
            assert_eq!(opacity, 0.0, "{state:?}");
            for state in grounded {
                let mut shown = opacity;
                for _ in 0..8 {
                    shown = fade_shadow(shown, state, FRAME);
                    assert!(shown < 1.0, "{state:?} faded in too fast");
                }
                shown = fade_shadow(shown, state, FRAME);
                assert_eq!(shown, 1.0, "{state:?}");
            }
        }
    }

    #[test]
    fn seeded_ten_minutes_among_windows_always_leave_window_tops() {
        let tall = Window {
            id: 1,
            rect: Rect::from_origin_size(Point::new(260.0, 470.0), Point::new(440.0, 500.0)),
        };
        let raised = Window {
            id: 2,
            rect: Rect::from_origin_size(Point::new(880.0, 520.0), Point::new(300.0, 240.0)),
        };
        let world = World::new(SCREEN, &[tall, raised]);
        for seed in [42, 7, 11] {
            let mut pet = Critter::new(&world, seed);
            pet.body = Body {
                walk_speed: DEFAULT_WALK_SPEED,
                ..NAIWA
            };
            let mut visits = BTreeMap::new();
            let mut uninterrupted = 0;
            let mut on_top = 0;
            let mut longest = 0;
            let mut tops = 0;
            let mut window_climbs = 0;
            for _ in 0..36_000 {
                let previous = pet;
                pet = step(&world, pet, FRAME, Input::Free);
                assert_eq!(world.bounds.clamp(pet.feet), pet.feet);
                if previous.state.name() == pet.state.name() {
                    uninterrupted += 1;
                    assert!(
                        uninterrupted < 25 * 60,
                        "seed {seed} stuck in {}",
                        pet.state.name()
                    );
                } else {
                    uninterrupted = 0;
                    *visits.entry(pet.state.name()).or_insert(0) += 1;
                }
                let support = pet.support();
                if support.is_some_and(|id| id.window.is_some() && id.edge == Edge::Top) {
                    if previous.support() != support {
                        tops += 1;
                    }
                    on_top += 1;
                    longest = longest.max(on_top);
                    assert!(on_top < 60 * 60, "seed {seed} stayed on a window top");
                } else {
                    on_top = 0;
                }
                if matches!(pet.state, State::Climb(_))
                    && !matches!(previous.state, State::Climb(_))
                    && support.is_some_and(|id| id.window.is_some())
                {
                    window_climbs += 1;
                }
            }
            println!(
                "seed {seed}: {tops} window tops, longest stay {:.1}s, {window_climbs} window climbs",
                f64::from(longest) * FRAME
            );
            assert!(tops >= 3, "seed {seed}: {tops} window tops");
            assert!(window_climbs >= 1, "seed {seed}: no window climbs");
            for name in ["idle", "walk", "sit", "climb", "jump", "fall", "land"] {
                assert!(visits.contains_key(name), "seed {seed} {name}: {visits:?}");
            }
        }
    }
}
