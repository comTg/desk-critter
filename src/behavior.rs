use crate::motion::Point;
use crate::settings::Activity;
use crate::world::{Edge, GROUND, Surface, SurfaceId, World};

const GRAVITY: f64 = 1_180.0;
pub const DEFAULT_WALK_SPEED: f64 = 106.0;
const CLIMB_SPEED: f64 = 135.0;
const MAX_WINDOW_SHIFT: f64 = 92.0;
const MAX_WALL_REACH: f64 = 210.0;

#[derive(Clone, Copy)]
pub enum Input {
    Free,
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
    Climb(f64),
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
            Self::Sit(_) => ("sit", false),
            Self::Climb(_) => ("climb", true),
            Self::Jump { .. } | Self::Fall(_) => ("fall", true),
            Self::Land(_) => ("land", false),
            Self::Held => ("dangle", true),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Jump { .. } => "jump",
            Self::Held => "held",
            _ => self.animation().0,
        }
    }

    pub fn animated_at_refresh_rate(self) -> bool {
        matches!(
            self,
            Self::Walk { .. } | Self::Climb(_) | Self::Jump { .. } | Self::Fall(_) | Self::Held
        )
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
    pub walk_speed: f64,
    attachment: Option<Attachment>,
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
            walk_speed: DEFAULT_WALK_SPEED,
            attachment: None,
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

    fn attach(&mut self, surface: Surface) {
        self.attachment = Some(Attachment {
            id: surface.id,
            origin: surface.origin,
        });
    }

    fn idle(&mut self) {
        self.state = State::Idle(0.8 + 1.85 * self.unit_random());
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

    pub fn relocate(&mut self, world: &World, feet: Point, ground: bool) {
        self.feet = world.bounds.clamp(feet);
        self.attachment = None;
        if ground || self.feet.y == world.bounds.bottom {
            self.feet.y = world.bounds.bottom;
            self.attach(world.at(GROUND, self.feet).expect("screen ground"));
            self.idle();
        } else {
            self.state = State::Fall(Point::default());
        }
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
            return pet;
        }
        Input::Release { feet, velocity } => {
            pet.feet = world.bounds.clamp(feet);
            pet.face(velocity.x);
            pet.state = State::Fall(velocity);
            pet.attachment = None;
            return pet;
        }
        Input::Free => {}
    }

    let surface = follow_support(world, &mut pet);
    if let Some(surface) = surface
        && activity != Activity::Free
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
        State::Idle(time) | State::Sit(time) | State::Land(time) => {
            if time > dt {
                pet.state = match pet.state {
                    State::Sit(_) => State::Sit(time - dt),
                    State::Land(_) => State::Land(time - dt),
                    _ => State::Idle(time - dt),
                };
            } else if let Some(surface) = surface {
                if matches!(pet.state, State::Idle(_)) {
                    choose_activity(world, &mut pet, surface);
                } else {
                    pet.idle();
                }
            }
        }
        State::Walk { target, wall } => {
            if let Some(surface) = surface {
                let target = target.clamp(surface.start, surface.end);
                let distance = target - pet.feet.x;
                pet.face(distance);
                let stride = pet.walk_speed * dt;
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
        State::Climb(target) => {
            if let Some(surface) = surface {
                let target = target.clamp(surface.start, surface.end);
                let distance = target - pet.feet.y;
                if distance.abs() <= CLIMB_SPEED * dt {
                    pet.feet.y = target;
                    finish_climb(world, &mut pet, surface);
                } else {
                    pet.feet.y += distance.signum() * CLIMB_SPEED * dt;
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
    let surface = world
        .surfaces
        .iter()
        .copied()
        .filter(|surface| surface.id == support.id)
        .find(|surface| {
            let shift = surface.origin - support.origin;
            shift.x.hypot(shift.y) <= MAX_WINDOW_SHIFT && surface.contains(previous + shift)
        });
    if let Some(surface) = surface {
        let shift = surface.origin - support.origin;
        pet.feet = previous + shift;
        pet.attach(surface);
        match &mut pet.state {
            State::Walk { target, .. } => *target += shift.x,
            State::Climb(target) => *target += shift.y,
            _ => {}
        }
    } else {
        pet.feet = world.bounds.clamp(previous);
        pet.attachment = None;
        pet.state = State::Fall(Point::default());
    }
    surface
}

fn choose_activity(world: &World, pet: &mut Critter, surface: Surface) {
    let roll = pet.unit_random();
    if pet.special_cooldown == 0.0 {
        if roll < 0.40
            && let Some(velocity) = choose_jump(world, pet, surface.id)
        {
            pet.face(velocity.x);
            pet.state = State::Jump {
                velocity,
                wall: None,
            };
            pet.attachment = None;
            pet.special_cooldown = 3.2;
            return;
        }
        if roll < 0.48
            && let Some((wall, x)) = choose_wall(world, pet, surface)
        {
            pet.state = State::Walk {
                target: x,
                wall: Some(wall),
            };
            pet.special_cooldown = 4.0;
            return;
        }
        if roll > 0.86 {
            pet.state = State::Sit(4.0 + 4.5 * pet.unit_random());
            pet.special_cooldown = 9.0;
            return;
        }
    }

    let direction = if pet.unit_random() < 0.5 { -1.0 } else { 1.0 };
    let distance = 40.0 + 230.0 * pet.unit_random();
    let mut target = (pet.feet.x + direction * distance).clamp(surface.start, surface.end);
    if (target - pet.feet.x).abs() < 22.0 {
        target = (pet.feet.x - direction * distance).clamp(surface.start, surface.end);
    }
    pet.state = State::Walk { target, wall: None };
}

fn choose_wall(world: &World, pet: &mut Critter, surface: Surface) -> Option<(SurfaceId, f64)> {
    let mut choice = None;
    let mut eligible = 0.0;
    for wall in world.surfaces.iter().copied().filter(|s| !s.horizontal()) {
        if surface.id.window.is_some() && wall.id.window != surface.id.window {
            continue;
        }
        let approach = if wall.id.window.is_some() {
            440.0
        } else {
            310.0
        };
        if (wall.fixed - pet.feet.x).abs() <= approach
            && wall.end - wall.start >= 48.0
            && (surface.contains(wall.point(wall.start))
                || surface.contains(wall.point(wall.end))
                || reachable_wall(pet.feet.y, surface, wall))
        {
            eligible += 1.0;
            if pet.unit_random() * eligible < 1.0 {
                choice = Some((wall.id, wall.fixed));
            }
        }
    }
    choice
}

fn reachable_wall(y: f64, surface: Surface, wall: Surface) -> bool {
    surface.id == GROUND
        && wall.id.window.is_some()
        && surface.contains(surface.point(wall.fixed))
        && (0.0..=MAX_WALL_REACH).contains(&(y - wall.end))
}

fn start_climb(world: &World, pet: &mut Critter, id: SurfaceId) -> bool {
    if let Some(wall) = world.at(id, pet.feet) {
        attach_to_wall(pet, wall);
        return true;
    }
    let Some(ground) = world.at(GROUND, pet.feet) else {
        return false;
    };
    let Some(wall) = world.surfaces.iter().copied().find(|wall| {
        wall.id == id
            && (wall.fixed - pet.feet.x).abs() < 1e-6
            && reachable_wall(pet.feet.y, ground, *wall)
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

fn attach_to_wall(pet: &mut Critter, wall: Surface) {
    let id = wall.id;
    let target = if (pet.feet.y - wall.start).abs() < (pet.feet.y - wall.end).abs() {
        wall.end
    } else {
        wall.start
    };
    pet.face(match (id.window.is_none(), id.edge) {
        (true, Edge::Left) | (false, Edge::Right) => -1.0,
        _ => 1.0,
    });
    pet.attach(wall);
    pet.state = State::Climb(target);
}

fn finish_climb(world: &World, pet: &mut Critter, wall: Surface) {
    let top = SurfaceId {
        window: wall.id.window,
        edge: Edge::Top,
    };
    if let Some(surface) = world
        .at(top, pet.feet)
        .or_else(|| world.at(GROUND, pet.feet))
    {
        pet.attach(surface);
        pet.idle();
    } else {
        pet.attachment = None;
        pet.state = State::Fall(Point::new(-f64::from(pet.facing) * 145.0, 0.0));
    }
}

fn choose_jump(world: &World, pet: &mut Critter, origin: SurfaceId) -> Option<Point> {
    let mut choice = None;
    let mut eligible = 0.0;
    for surface in world.surfaces.iter().copied() {
        if !surface.horizontal() || surface.id == GROUND || surface.id == origin {
            continue;
        }
        let inset = ((surface.end - surface.start) / 2.0).min(34.0);
        let x = pet.feet.x.clamp(surface.start + inset, surface.end - inset);
        let Some(velocity) = jump_velocity(world, pet.feet, surface.point(x)) else {
            continue;
        };
        eligible += 1.0;
        if pet.unit_random() * eligible < 1.0 {
            choice = Some(velocity);
        }
    }
    choice
}

fn jump_velocity(world: &World, from: Point, to: Point) -> Option<Point> {
    let higher = from.y.min(to.y);
    let apex = (higher - 55.0).max(world.bounds.top);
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
        && let Some(wall) = world.surfaces.iter().copied().find(|wall| {
            wall.id == id
                && (wall.fixed - start.x).abs() < 1e-6
                && next_y <= wall.end
                && start.y >= wall.end
        })
    {
        pet.feet = wall.point(wall.end);
        attach_to_wall(pet, wall);
        return;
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
    const FRAME: f64 = 1.0 / 60.0;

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
    fn walks_inward_near_edge_or_connects_to_wall() {
        let world = World::new(SCREEN, &[]);
        let mut pet = Critter::new(&world, 42);
        pet.feet.x = world.bounds.left;
        pet.special_cooldown = 4.0;
        let ground = world.at(GROUND, pet.feet).unwrap();
        choose_activity(&world, &mut pet, ground);
        assert!(matches!(pet.state, State::Walk { target, .. } if target > pet.feet.x));
        let wall = SurfaceId {
            window: None,
            edge: Edge::Left,
        };
        pet.feet.x += 2.0;
        pet.state = State::Walk {
            target: world.bounds.left,
            wall: Some(wall),
        };
        pet = step(&world, pet, 0.05, Input::Free);
        assert_eq!(pet.support(), Some(wall));
        assert!(matches!(pet.state, State::Climb(_)));
        let next = step(&world, pet, 0.05, Input::Free);
        assert!(next.feet.y < pet.feet.y);
    }

    #[test]
    fn seeded_ten_minute_simulation_stays_inside_and_keeps_changing_behavior() {
        let world = World::new(SCREEN, &[]);
        let mut pet = Critter::new(&world, 42);
        let mut visits = BTreeMap::new();
        let mut uninterrupted = 0;
        for _ in 0..36_000 {
            let previous = pet.state.name();
            pet = step(&world, pet, FRAME, Input::Free);
            assert_eq!(world.bounds.clamp(pet.feet), pet.feet);
            if previous == pet.state.name() {
                uninterrupted += 1;
                assert!(uninterrupted < 600);
            } else {
                uninterrupted = 0;
                *visits.entry(pet.state.name()).or_insert(0) += 1;
            }
        }
        for name in ["idle", "walk", "sit", "climb", "fall", "land"] {
            assert!(visits.contains_key(name), "{name}: {visits:?}");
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
        let top = SurfaceId {
            window: Some(10),
            edge: Edge::Top,
        };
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
    fn jumps_from_ground_to_window_wall_and_climbs_onto_top() {
        let window = Window {
            id: 12,
            rect: Rect::from_origin_size(Point::new(400.0, 300.0), Point::new(245.0, 490.0)),
        };
        let world = World::new(SCREEN, &[window]);
        let mut pet = Critter::new(&world, 42);
        pet.feet.x = window.rect.left;
        let wall = SurfaceId {
            window: Some(window.id),
            edge: Edge::Left,
        };
        assert!(start_climb(&world, &mut pet, wall));
        assert!(matches!(pet.state, State::Jump {wall: Some(id), ..} if id == wall));
        let mut climbed = false;
        for _ in 0..360 {
            pet = step(&world, pet, FRAME, Input::Free);
            climbed |= pet.support() == Some(wall);
            if pet
                .support()
                .is_some_and(|id| id.window == Some(window.id) && id.edge == Edge::Top)
            {
                break;
            }
        }
        assert!(climbed);
        assert_eq!(pet.feet, Point::new(window.rect.left, window.rect.top));
    }

    #[test]
    fn jump_lands_on_a_different_window() {
        let first = Window {
            id: 10,
            rect: Rect::from_origin_size(Point::new(220.0, 710.0), Point::new(250.0, 180.0)),
        };
        let second = Window {
            id: 11,
            rect: Rect::from_origin_size(Point::new(550.0, 650.0), Point::new(220.0, 190.0)),
        };
        let world = World::new(SCREEN, &[first, second]);
        let mut pet = Critter::new(&world, 42);
        let top = SurfaceId {
            window: Some(first.id),
            edge: Edge::Top,
        };
        pet.feet = Point::new(425.0, first.rect.top);
        let velocity = choose_jump(&world, &mut pet, top).expect("reachable adjacent window");
        pet.attachment = None;
        pet.state = State::Jump {
            velocity,
            wall: None,
        };
        for _ in 0..90 {
            pet = step(&world, pet, FRAME, Input::Free);
            if matches!(pet.state, State::Land(_)) {
                break;
            }
        }
        assert_eq!(pet.support().and_then(|id| id.window), Some(second.id));
        assert_eq!(pet.feet.y, second.rect.top);
    }
}
