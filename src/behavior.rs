use crate::deck::{Deck, Show};
use crate::motion::Point;
use crate::prop::{PropKind, PropMotion, PropPhase};
use crate::scene::{self, Cue, Portal};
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
/// How long a pet stands before a short show may start, in seconds.
const SETTLED: f64 = 0.35;
/// The lowest roll, out of one, that lies down for a rest on the ground: the rarest rest.
const LIE_ROLL: f64 = 0.97;
/// Seconds spent lying, lying down included: the shortest rest and its random extra.
const LIE_SECONDS: (f64, f64) = (10.0, 6.0);
/// The least time from getting up to lying down again; a rest chosen sooner sits instead.
const LIE_GAP: f64 = 600.0;
/// Seconds of free activity between rounds of the show rotation: the least and its extra.
const SHOW_INTERVAL: (f64, f64) = (240.0, 240.0);
/// How long a due round waits for a show to fit before it is given up, in seconds.
pub const SHOW_WAIT: f64 = 30.0;
/// The most idle fidgets a pet can list.
pub const MAX_FIDGETS: usize = 8;
/// Seconds of free activity from one fidget to the next being due: the least and its extra.
const FIDGET_INTERVAL: (f64, f64) = (50.0, 40.0);
/// A support that stays put this long ends a ride; one that then moves starts a new one.
pub const RIDE_SETTLE: f64 = 0.3;

pub const CLIMB_TOP_SAMPLES: usize = 25;

/// Bracing on a window that is carried sideways: the clip opens the arms, holds the pose
/// at `hold` seconds for as long as the window keeps moving, then closes them.
#[derive(Clone, Copy, Debug)]
pub struct Ride {
    pub seconds: f64,
    pub hold: f64,
}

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
    pub sit_seconds: f64,
    pub poke_seconds: Option<f64>,
    pub peek_seconds: Option<f64>,
    pub props: [Option<PropMotion>; PropKind::COUNT],
    pub can_think: bool,
    /// The walking turn from the camera, also used while fishing off a window's side.
    pub walk_yaw: f32,
    pub ride: Option<Ride>,
    /// The stretch after a natural rise; its sweep is the room it needs overhead.
    pub stretch: Option<PropMotion>,
    pub hesitate_seconds: Option<f64>,
    pub rain: bool,
    pub door: bool,
    /// Clip lengths of the short fidgets that may play over a settled idle.
    pub fidgets: [Option<f64>; MAX_FIDGETS],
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
            sit_seconds: 0.0,
            poke_seconds: None,
            peek_seconds: None,
            props: [None; PropKind::COUNT],
            can_think: false,
            walk_yaw: REST_YAW,
            ride: None,
            stretch: None,
            hesitate_seconds: None,
            rain: false,
            door: false,
            fidgets: [None; MAX_FIDGETS],
        }
    }
}

#[derive(Clone, Copy)]
pub enum Input {
    Free,
    Pressed,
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
    Seated(f64),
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
    Prop {
        phase: PropPhase,
        rest: PropRest,
    },
    Rain {
        elapsed: f64,
        remaining: f64,
        height: f64,
    },
    Door(Portal),
    /// Arms out on a window being carried sideways; `phase` is the clip time.
    Ride {
        phase: f64,
        rest: PropRest,
    },
    /// Stretching after getting up on its own; the clip time.
    Stretch(f64),
    /// A beat before a decided jump to another window.
    Hesitate {
        remaining: f64,
        leap: Leap,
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

/// A fidget playing over a settled idle: its place in the body's list and the clip time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fidget {
    pub index: usize,
    pub elapsed: f64,
}

/// A jump's target, kept to check again just before take-off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Leap {
    pub target: SurfaceId,
    /// The target window's origin when the jump was chosen.
    pub origin: Point,
    pub to: Point,
}

#[derive(Clone, Copy, Debug)]
pub enum PropRest {
    Idle(f64),
    Sit(f64),
}

impl PropRest {
    fn from_state(state: State) -> Option<Self> {
        match state {
            State::Idle(remaining) => Some(Self::Idle(remaining)),
            State::Sit(remaining) | State::Seated(remaining) => Some(Self::Sit(remaining)),
            _ => None,
        }
    }

    fn resume(self) -> State {
        match self {
            Self::Idle(remaining) => State::Idle(remaining),
            Self::Sit(remaining) => State::Seated(remaining),
        }
    }
}

impl State {
    pub fn animation(self) -> (&'static str, bool) {
        match self {
            Self::Idle(_) => ("idle", true),
            Self::Walk { .. } => ("walk", true),
            Self::Sit(_) | Self::Seated(_) | Self::Proud(_) => ("sit", false),
            Self::Lie(_) | Self::Rise(_) => ("lie", false),
            Self::Think(_) | Self::Look(_) => ("think", false),
            Self::Poke(_) => ("poke", false),
            Self::Peek { .. } => ("peek", false),
            Self::Prop { phase, .. } => (phase.kind.name(), false),
            Self::Rain { .. } => ("rain", false),
            Self::Door(portal) => (scene::door_cue(portal.elapsed).action, false),
            Self::Ride { .. } => ("ride", false),
            Self::Stretch(_) => ("stretch", false),
            Self::Hesitate { .. } => ("hesitate", false),
            Self::Climb(_) | Self::Descend { .. } => ("climb", true),
            Self::Traverse { .. } => ("climb-top", false),
            Self::Jump { .. } | Self::Fall(_) => ("fall", true),
            Self::Land(_) => ("land", false),
            Self::Held => ("dangle", true),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Rain { elapsed, .. }
                if (scene::RAIN_DRENCH..scene::RAIN_CLEAR).contains(&elapsed) =>
            {
                "rain-downpour"
            }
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
                | Self::Prop { .. }
                | Self::Rain { .. }
                | Self::Door(_)
                | Self::Ride { .. }
                | Self::Stretch(_)
                | Self::Hesitate { .. }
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
            Self::Sit(_)
                | Self::Seated(_)
                | Self::Lie(_)
                | Self::Think(_)
                | Self::Proud(_)
                | Self::Look(_)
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
                    | Self::Prop { .. }
                    | Self::Rain { .. }
                    | Self::Door(_)
                    | Self::Ride { .. }
                    | Self::Stretch(_)
                    | Self::Hesitate { .. }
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
    /// Draws the time between rounds of shows; never the route's own random sequence.
    prop_random: u64,
    /// Seconds of free activity until the next round of shows is due.
    prop_wait: f64,
    /// While positive, a due round waits this much longer for a show to fit.
    show_window: f64,
    deck: Deck,
    /// Seconds since the pet last lay down or got up.
    since_lie: f64,
    fidget: Option<Fidget>,
    /// Seconds of free activity until the next fidget may play.
    fidget_wait: f64,
    /// Draws fidgets and the time between them, apart from the route's random sequence.
    fidget_random: u64,
    last_fidget: Option<usize>,
    idle_after_ground_walk: bool,
    idle_after_climb: bool,
    rest_age: f64,
    /// Seconds since the support last moved under the pet.
    support_still: f64,
    /// Lying down that nothing has interrupted, so getting up may end in a stretch.
    natural_rest: bool,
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
            prop_random: seed ^ 0x9cb4bfc759d15a87,
            prop_wait: 0.0,
            show_window: 0.0,
            deck: Deck::new(seed ^ 0x2545f4914f6cdd1d),
            since_lie: LIE_GAP,
            fidget: None,
            fidget_wait: 0.0,
            fidget_random: seed ^ 0x6a09e667f3bcc909,
            last_fidget: None,
            idle_after_ground_walk: false,
            idle_after_climb: false,
            rest_age: 0.0,
            support_still: 0.0,
            natural_rest: false,
        };
        critter.prop_wait = prop_interval(&mut critter.prop_random);
        critter.fidget_wait = fidget_interval(&mut critter.fidget_random);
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
            State::Rain { elapsed, .. } => return scene::rain_yaw(elapsed, self.facing, walk_yaw),
            State::Door(_) => 0.52,
            State::Prop { phase, .. } if phase.kind == PropKind::Fishing => walk_yaw,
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
        self.idle_after_ground_walk = false;
        self.idle_after_climb = false;
        self.rest_age = 0.0;
    }

    /// Ends a prop or another short show (a ride, a stretch, a hesitation) without replaying
    /// it later, and forgets a rest that may still end in a stretch.
    pub fn cancel_prop(&mut self) {
        self.natural_rest = false;
        self.fidget = None;
        match self.state {
            State::Prop { rest, .. } | State::Ride { rest, .. } => self.state = rest.resume(),
            State::Rain { remaining, .. } => self.state = State::Idle(remaining),
            State::Stretch(_) | State::Hesitate { .. } | State::Door(_) => self.idle(),
            _ => {}
        }
    }

    /// Whether a ride holds its braced pose because the window is still moving. Once the
    /// arms start to close, a later move doesn't stop them.
    pub fn ride_holding(self) -> bool {
        matches!(self.state, State::Ride { phase, .. }
            if self.support_still < RIDE_SETTLE
                && self.body.ride.is_some_and(|ride| phase == ride.hold))
    }

    pub fn fidget(self) -> Option<Fidget> {
        self.fidget
    }

    /// Plays, continues or ends a fidget after a step from `previous`. One plays only over
    /// a settled idle on a horizontal support during free activity, fits in what is left
    /// of that idle, and stops for good at any gesture, move of the support or change of
    /// state; its own timer and random draws leave the route untouched.
    fn update_fidget(
        &mut self,
        previous: &Critter,
        seconds: f64,
        input: Input,
        activity: Activity,
    ) {
        let seconds = seconds.max(0.0);
        let still = activity == Activity::Free
            && matches!(input, Input::Free)
            && matches!(previous.state, State::Idle(_))
            && self.support() == previous.support()
            && self.support().is_some_and(|id| id.edge == Edge::Top)
            && self.support_still >= SETTLED;
        let idle = match self.state {
            State::Idle(remaining) => Some(remaining),
            _ => None,
        };
        if let Some(mut fidget) = self.fidget {
            fidget.elapsed += seconds;
            let length = self.body.fidgets.get(fidget.index).copied().flatten();
            self.fidget = length
                .filter(|&length| idle.is_some() && still && fidget.elapsed < length)
                .map(|_| fidget);
            return;
        }
        let available = self.body.fidgets.iter().flatten().count();
        if activity != Activity::Free || available == 0 {
            return;
        }
        self.fidget_wait -= seconds;
        let Some(remaining) = idle else {
            return;
        };
        if self.fidget_wait > 0.0 || !still || self.rest_age < SETTLED {
            return;
        }
        let mut candidates = [0; MAX_FIDGETS];
        let mut len = 0;
        for (index, length) in self.body.fidgets.iter().enumerate() {
            if length.is_some_and(|length| length <= remaining)
                && (available == 1 || self.last_fidget != Some(index))
            {
                candidates[len] = index;
                len += 1;
            }
        }
        if len == 0 {
            return;
        }
        let pick = (unit_random(&mut self.fidget_random) * len as f64) as usize;
        let index = candidates[pick.min(len - 1)];
        self.fidget = Some(Fidget {
            index,
            elapsed: 0.0,
        });
        self.last_fidget = Some(index);
        self.fidget_wait = fidget_interval(&mut self.fidget_random);
    }

    pub fn scene_cue(&self) -> Option<Cue> {
        match self.state {
            State::Rain { elapsed, .. } => Some(scene::rain_cue(elapsed, self.facing)),
            State::Door(portal) => Some(scene::door_cue(portal.elapsed)),
            _ => None,
        }
    }

    pub fn prop_phase(self) -> Option<PropPhase> {
        match self.state {
            State::Prop { phase, .. } => Some(phase),
            State::Rain { elapsed, .. } => Some(PropPhase {
                kind: PropKind::Umbrella,
                elapsed,
            }),
            _ => None,
        }
    }

    fn prop_motion(&self, kind: PropKind) -> Option<PropMotion> {
        self.body.props[kind as usize]
            .filter(|motion| motion.seconds.is_finite() && motion.seconds > 0.0)
    }

    /// The shows with the assets they need, as `Show::bit` flags.
    fn shows(&self) -> u16 {
        Show::ALL
            .into_iter()
            .filter(|&show| match show {
                Show::Prop(kind) => self.prop_motion(kind).is_some(),
                Show::Rain => self.body.rain,
                Show::Door => self.body.door,
            })
            .fold(0, |shows, show| shows | show.bit())
    }

    /// Counts free activity down to the next round of shows, then keeps the round open
    /// while it waits for a show to fit. Returns whether a show may start now.
    fn show_due(&mut self, seconds: f64) -> bool {
        let shows = self.shows();
        if shows == 0 {
            return false;
        }
        self.deck.deal(shows);
        if self.show_window > 0.0 {
            self.show_window -= seconds;
            if self.show_window > 0.0 {
                return true;
            }
            // Nothing fit in time: drop this round; every show keeps its place.
            self.end_round();
            return false;
        }
        self.prop_wait -= seconds;
        if self.prop_wait > 0.0 {
            return false;
        }
        self.show_window = SHOW_WAIT;
        true
    }

    fn end_round(&mut self) {
        self.show_window = 0.0;
        self.prop_wait = prop_interval(&mut self.prop_random);
    }

    /// The order the shows are offered in.
    #[cfg(test)]
    pub fn deck(&self) -> &[Show] {
        self.deck.cards()
    }

    fn prop_fits(&self, world: &World, surface: Surface, kind: PropKind) -> bool {
        let Some(motion) = self.prop_motion(kind) else {
            return false;
        };
        let supported = match kind {
            PropKind::Cola | PropKind::Umbrella | PropKind::Fan | PropKind::Cups => {
                surface.id == GROUND
            }
            PropKind::Magnifier => surface.id.window.is_some(),
            PropKind::Handkerchief => true,
            PropKind::Fishing => return self.fishing_fits(world, surface, motion, self.facing),
        };
        let yaw = world.prop_view.map_or(self.yaw(REST_YAW), |(_, yaw)| yaw);
        let area = motion.sweep.project(self.feet, yaw, world.size);
        supported && surface.horizontal() && world.room_for_prop(area, surface)
    }

    /// Fishing faces a real corner of its window, with the line and catch hanging past
    /// that side. The pet turns side-on to cast, so the room is checked at that yaw.
    fn fishing_fits(
        &self,
        world: &World,
        surface: Surface,
        motion: PropMotion,
        facing: f32,
    ) -> bool {
        let Some(dip) = motion.dip else {
            return false;
        };
        let yaw = facing * self.body.walk_yaw;
        surface.horizontal()
            && world.room_past_side(
                motion.sweep.project(self.feet, yaw, world.size),
                dip.project(self.feet, yaw, world.size),
                surface,
                f64::from(facing),
            )
    }

    /// The way to face for a prop, if the prop fits the pet's state and room now.
    fn prop_facing(&self, world: &World, surface: Surface, kind: PropKind) -> Option<f32> {
        let eligible = match (kind, self.state) {
            (PropKind::Cola, State::Idle(time)) => {
                time > 0.0 && self.rest_age >= SETTLED && self.idle_after_ground_walk
            }
            (PropKind::Magnifier | PropKind::Umbrella | PropKind::Fishing, State::Idle(time)) => {
                time > 0.0 && self.rest_age >= SETTLED
            }
            (PropKind::Fan | PropKind::Cups, State::Sit(time)) => {
                time > 0.0 && self.rest_age >= self.body.sit_seconds.max(crate::animation::FADE)
            }
            (PropKind::Fan | PropKind::Cups, State::Seated(time)) => time > 0.0,
            (PropKind::Handkerchief, State::Idle(time)) => {
                time > 0.0 && self.rest_age >= SETTLED && self.idle_after_climb
            }
            _ => false,
        };
        if !eligible {
            None
        } else if kind == PropKind::Fishing {
            // Face whichever real corner the line can hang past, the current way first.
            self.prop_motion(kind).and_then(|motion| {
                [self.facing, -self.facing]
                    .into_iter()
                    .find(|&facing| self.fishing_fits(world, surface, motion, facing))
            })
        } else {
            self.prop_fits(world, surface, kind).then_some(self.facing)
        }
    }

    /// How a show would start now, and the way to face for it, if it fits.
    fn show_start(
        &self,
        world: &World,
        surface: Surface,
        show: Show,
        rest: PropRest,
    ) -> Option<(State, f32)> {
        if let Show::Prop(kind) = show {
            let phase = PropPhase { kind, elapsed: 0.0 };
            return self
                .prop_facing(world, surface, kind)
                .map(|facing| (State::Prop { phase, rest }, facing));
        }
        let State::Idle(remaining) = self.state else {
            return None;
        };
        if remaining <= 0.0 || self.rest_age < SETTLED || !surface.horizontal() {
            return None;
        }
        if show == Show::Rain {
            if surface.id != GROUND || !self.body.rain {
                return None;
            }
            let height = world.body_height();
            [self.facing, -self.facing]
                .into_iter()
                .find(|&facing| {
                    let end = self.feet.x + f64::from(facing) * scene::RAIN_TRAVEL * height;
                    scene::rain_room(world, surface, self.feet, end)
                })
                .map(|facing| {
                    let rain = State::Rain {
                        elapsed: 0.0,
                        remaining,
                        height,
                    };
                    (rain, facing)
                })
        } else if self.body.door && self.support_still >= SETTLED {
            scene::plan_portal(world, surface, self.feet).map(|portal| (State::Door(portal), 1.0))
        } else {
            None
        }
    }

    /// The first show in the deck that fits now, how it starts and the way to face.
    fn choose_show(&self, world: &World, surface: Surface) -> Option<(Show, State, f32)> {
        let rest = PropRest::from_state(self.state)?;
        self.deck.cards().iter().find_map(|&show| {
            self.show_start(world, surface, show, rest)
                .map(|(state, facing)| (show, state, facing))
        })
    }

    fn step_door(&mut self, world: &World, mut portal: Portal, dt: f64) {
        let previous_elapsed = portal.elapsed;
        portal.elapsed = (portal.elapsed + dt).min(scene::DOOR_END);
        let visible_exit =
            previous_elapsed >= scene::DOOR_EXIT && scene::door_cue(previous_elapsed).visible;
        let destination = if portal.elapsed < scene::DOOR_TRANSFER && !portal.returning {
            portal.entry
        } else if portal.returning {
            portal.elapsed = portal.elapsed.max(scene::DOOR_DARK);
            portal.entry
        } else {
            portal.exit
        };
        // The blank frames also cover a hidden return from an invalid exit. Don't move back
        // to the entry until the old presentation has had a chance to clear.
        if portal.returning && portal.elapsed < scene::DOOR_TRANSFER {
            self.state = State::Door(portal);
            return;
        }
        let following_same_site =
            (previous_elapsed < scene::DOOR_TRANSFER) == (portal.elapsed < scene::DOOR_TRANSFER);
        let follows = |surface: Surface| {
            self.attachment.is_none_or(|attachment| {
                let shift = surface.origin - attachment.origin;
                attachment.id != surface.id || shift.x.hypot(shift.y) <= MAX_WINDOW_SHIFT
            })
        };
        let location = destination
            .resolve(world)
            .filter(|(surface, _)| !following_same_site || follows(*surface));
        if !portal.returning
            && !following_same_site
            && portal
                .entry
                .resolve(world)
                .is_none_or(|(surface, _)| !follows(surface))
        {
            self.cancel_prop();
            follow_support(world, self);
        } else if let Some((surface, anchor)) = location {
            self.feet = anchor
                + Point::new(
                    scene::door_cue(portal.elapsed).offset * world.body_height(),
                    0.0,
                );
            self.attach(surface);
            if portal.elapsed >= scene::DOOR_END {
                self.idle();
            } else {
                self.state = State::Door(portal);
            }
        } else if portal.elapsed >= scene::DOOR_TRANSFER
            && !portal.returning
            && !visible_exit
            && portal.entry.resolve(world).is_some()
        {
            portal.returning = true;
            portal.elapsed = scene::DOOR_DARK;
            self.state = State::Door(portal);
        } else {
            self.cancel_prop();
            follow_support(world, self);
        }
    }

    fn stretch_fits(&self, world: &World, surface: Surface) -> bool {
        self.body
            .stretch
            .filter(|motion| motion.seconds.is_finite() && motion.seconds > 0.0)
            .is_some_and(|motion| {
                let area = motion
                    .sweep
                    .project(self.feet, self.facing * REST_YAW, world.size);
                surface.horizontal() && world.room_for_prop(area, surface)
            })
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
        unit_random(&mut self.random)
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

    /// Puts the pet at rest where it stands, settled long enough for a short show.
    #[cfg(test)]
    pub fn settle(&mut self, remaining: f64) {
        self.state = State::Idle(remaining);
        self.rest_age = 1.0;
        self.support_still = 1.0;
        self.prop_wait = 1e6;
    }

    pub fn relocate(&mut self, world: &World, feet: Point, ground: bool) {
        self.cancel_prop();
        self.idle_after_climb = false;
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

pub(crate) fn unit_random(random: &mut u64) -> f64 {
    *random = random.wrapping_add(0x9e3779b97f4a7c15);
    let mut value = *random;
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d049bb133111eb);
    ((value ^ (value >> 31)) >> 11) as f64 / (1_u64 << 53) as f64
}

fn prop_interval(random: &mut u64) -> f64 {
    SHOW_INTERVAL.0 + SHOW_INTERVAL.1 * unit_random(random)
}

fn fidget_interval(random: &mut u64) -> f64 {
    FIDGET_INTERVAL.0 + FIDGET_INTERVAL.1 * unit_random(random)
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
    pet: Critter,
    seconds: f64,
    input: Input,
    activity: Activity,
    cursor: Point,
) -> Critter {
    let mut next = advance(world, pet, seconds, input, activity, cursor);
    next.update_fidget(&pet, seconds, input, activity);
    next
}

fn advance(
    world: &World,
    mut pet: Critter,
    seconds: f64,
    input: Input,
    activity: Activity,
    cursor: Point,
) -> Critter {
    let dt = seconds.clamp(0.0, 0.1);
    if matches!(pet.state, State::Lie(_) | State::Rise(_)) {
        pet.since_lie = 0.0;
    } else {
        pet.since_lie += dt;
    }
    let show_due = activity == Activity::Free && pet.show_due(seconds.max(0.0));
    if activity != Activity::Free || !matches!(input, Input::Free) {
        pet.cancel_prop();
        pet.idle_after_climb = false;
        pet.rest_age = 0.0;
    } else if matches!(pet.state, State::Idle(_) | State::Sit(_)) {
        pet.rest_age += dt;
    }
    let special_cooldown = pet.special_cooldown;
    pet.special_cooldown = (special_cooldown - dt).max(0.0);
    if activity != Activity::Free {
        pet.idle_after_ground_walk = false;
    }
    match input {
        Input::Hold(feet) => {
            pet.idle_after_ground_walk = false;
            pet.feet = world.bounds.clamp(feet);
            pet.state = State::Held;
            pet.attachment = None;
            pet.tossed = false;
            pet.look_at = None;
            return pet;
        }
        Input::Release { feet, velocity } => {
            pet.idle_after_ground_walk = false;
            pet.feet = world.bounds.clamp(feet);
            pet.face(velocity.x);
            pet.state = State::Fall(velocity);
            pet.attachment = None;
            pet.tossed = true;
            pet.look_at = None;
            return pet;
        }
        Input::Free | Input::Pressed | Input::Poke(_) => {}
    }

    if let State::Door(portal) = pet.state {
        pet.step_door(world, portal, dt);
        pet.special_cooldown = special_cooldown;
        return pet;
    }
    let previous_support = pet.support();
    let (surface, shift) = follow_support(world, &mut pet);
    let moved = shift != Point::default();
    let still_before = pet.support_still;
    pet.support_still = if moved { 0.0 } else { pet.support_still + dt };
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
    let on_ground = surface.is_some_and(|surface| surface.id == GROUND);
    if !on_ground {
        pet.idle_after_ground_walk = false;
    }
    if !surface.is_some_and(Surface::horizontal) {
        pet.idle_after_climb = false;
    }
    if let State::Prop { phase, .. } = pet.state
        && !surface.is_some_and(|surface| pet.prop_fits(world, surface, phase.kind))
    {
        pet.cancel_prop();
    } else if show_due
        && matches!(input, Input::Free)
        && pet.fidget.is_none()
        && let Some(surface) = surface
        && let Some((show, state, facing)) = pet.choose_show(world, surface)
    {
        pet.facing = facing;
        pet.state = state;
        pet.deck.played(show);
        pet.end_round();
        pet.idle_after_ground_walk = false;
        pet.idle_after_climb = false;
        // Adding the one-shot shouldn't advance the ordinary route's cooldown or idle.
        pet.special_cooldown = special_cooldown;
        return pet;
    }
    // A window carried sideways under a settled pet: brace once per movement.
    if activity == Activity::Free
        && matches!(input, Input::Free)
        && pet.body.ride.is_some()
        && let State::Idle(remaining) = pet.state
        && remaining > 0.0
        && pet.rest_age >= SETTLED
        && moved
        && still_before >= RIDE_SETTLE
        && shift.x.abs() >= shift.y.abs()
        && surface.is_some_and(|surface| surface.horizontal() && surface.id.window.is_some())
    {
        pet.state = State::Ride {
            phase: 0.0,
            rest: PropRest::Idle(remaining),
        };
        pet.special_cooldown = special_cooldown;
        return pet;
    }
    if let Input::Poke(x) = input
        && let Some(seconds) = pet.body.poke_seconds
        && surface.is_some_and(Surface::horizontal)
        && !matches!(pet.state, State::Poke(_) | State::Land(_))
    {
        pet.face(x - pet.feet.x);
        pet.state = State::Poke(seconds);
        pet.idle_after_ground_walk = false;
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
        | State::Seated(ref mut time)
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
                    State::Idle(_) => {
                        pet.idle_after_ground_walk = false;
                        pet.idle_after_climb = false;
                        pet.rest_age = 0.0;
                        choose_activity(world, &mut pet, surface);
                    }
                    State::Lie(_) if let Some(duration) = pet.body.lie_seconds => {
                        pet.state = State::Rise(duration);
                    }
                    State::Rise(_)
                        if std::mem::take(&mut pet.natural_rest)
                            && pet.stretch_fits(world, surface) =>
                    {
                        pet.state = State::Stretch(0.0);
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
                        pet.idle_after_ground_walk = on_ground && activity == Activity::Free;
                    }
                } else {
                    pet.feet.x += distance.signum() * stride;
                }
            }
        }
        State::Prop { mut phase, rest } => {
            let duration = pet
                .prop_motion(phase.kind)
                .expect("disabled prop was cancelled above")
                .seconds;
            phase.elapsed += seconds.max(0.0);
            if phase.elapsed >= duration {
                pet.cancel_prop();
            } else {
                pet.state = State::Prop { phase, rest };
            }
            pet.special_cooldown = special_cooldown;
        }
        State::Rain {
            elapsed,
            remaining,
            height,
        } => {
            let next = (elapsed + dt).min(scene::RAIN_END);
            let direction = f64::from(pet.facing);
            let end = pet.feet.x
                + (scene::RAIN_TRAVEL - scene::rain_distance(elapsed)) * height * direction;
            if let Some(ground) = surface
                && height == world.body_height()
                && scene::rain_room(world, ground, pet.feet, end)
            {
                pet.feet.x += (scene::rain_distance(next) - scene::rain_distance(elapsed))
                    * height
                    * direction;
                if next < scene::RAIN_END {
                    pet.state = State::Rain {
                        elapsed: next,
                        remaining,
                        height,
                    };
                } else {
                    pet.cancel_prop();
                }
                pet.special_cooldown = special_cooldown;
            } else {
                pet.cancel_prop();
            }
        }
        State::Door(_) => unreachable!("door has its own support transition"),
        State::Ride { phase, rest } => {
            pet.state = match pet.body.ride {
                Some(ride) => {
                    let next = phase + seconds.max(0.0);
                    // Hold the braced pose while the window moves; once past it, finish.
                    let phase = if phase <= ride.hold && pet.support_still < RIDE_SETTLE {
                        next.min(ride.hold)
                    } else {
                        next
                    };
                    if phase >= ride.seconds {
                        rest.resume()
                    } else {
                        State::Ride { phase, rest }
                    }
                }
                None => rest.resume(),
            };
            pet.special_cooldown = special_cooldown;
        }
        State::Stretch(elapsed) => {
            let elapsed = elapsed + seconds.max(0.0);
            if let (Some(surface), Some(motion)) = (surface, pet.body.stretch)
                && elapsed < motion.seconds
                && pet.stretch_fits(world, surface)
            {
                pet.state = State::Stretch(elapsed);
            } else {
                pet.idle();
            }
        }
        State::Hesitate { remaining, leap } => {
            if surface.is_some() {
                if remaining > dt {
                    pet.state = State::Hesitate {
                        remaining: remaining - dt,
                        leap,
                    };
                } else if let Some(velocity) = leap_velocity(world, &pet, leap) {
                    pet.face(velocity.x);
                    pet.state = State::Jump {
                        velocity,
                        wall: None,
                    };
                    pet.attachment = None;
                } else {
                    pet.idle();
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

/// Moves the pet with its support. Returns the support, if kept, and how far it moved.
fn follow_support(world: &World, pet: &mut Critter) -> (Option<Surface>, Point) {
    let Some(support) = pet.attachment else {
        return (None, Point::default());
    };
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
        (Some(surface), shift)
    } else {
        pet.feet = world.bounds.clamp(previous);
        pet.attachment = None;
        pet.tossed = false;
        pet.state = State::Fall(Point::default());
        (None, Point::default())
    }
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
            if let Some((velocity, leap)) = choose_jump(world, pet, surface) {
                pet.face(velocity.x);
                if let Some(remaining) = pet.body.hesitate_seconds
                    && !ground
                    && leap.target.window.is_some()
                    && leap.target.window != surface.id.window
                {
                    // Eye the other window first; the jump is checked again before take-off.
                    pet.state = State::Hesitate { remaining, leap };
                } else {
                    pet.state = State::Jump {
                        velocity,
                        wall: None,
                    };
                    pet.attachment = None;
                }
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
        pet.state = if roll >= LIE_ROLL
            && pet.body.lie_seconds.is_some()
            && room_to_lie
            && pet.since_lie >= LIE_GAP
        {
            State::Lie(LIE_SECONDS.0 + LIE_SECONDS.1 * duration)
        } else if roll < 0.78 && pet.body.can_think {
            State::Think(5.0 + 5.0 * duration)
        } else {
            State::Sit(if ground {
                8.0 + 7.0 * duration
            } else {
                5.0 + 4.0 * duration
            })
        };
        pet.natural_rest = matches!(pet.state, State::Lie(_));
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
            let descended = matches!(pet.state, State::Descend { .. });
            pet.idle();
            pet.idle_after_climb = descended;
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
        pet.idle_after_climb = true;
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
fn jumps(world: &World, pet: &Critter, origin: Surface) -> Vec<(Option<u32>, Point, Leap)> {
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
            let leap = Leap {
                target: surface.id,
                origin: surface.origin,
                to,
            };
            velocities.push((pet.roomy_perch(world, surface), velocity, leap));
        }
    }
    velocities
}

fn choose_jump(world: &World, pet: &mut Critter, origin: Surface) -> Option<(Point, Leap)> {
    let velocities = jumps(world, pet, origin);
    if velocities.is_empty() {
        return None;
    }
    if let Some(window) = pet.favor_window()
        && let Some(&(_, velocity, leap)) = velocities.iter().find(|(id, _, _)| *id == Some(window))
    {
        return Some((velocity, leap));
    }
    let pick = (pet.unit_random() * velocities.len() as f64) as usize;
    let (_, velocity, leap) = velocities[pick.min(velocities.len() - 1)];
    Some((velocity, leap))
}

/// The jump to a hesitation's target from where the pet stands now, while that target is
/// still the same visible window top.
fn leap_velocity(world: &World, pet: &Critter, leap: Leap) -> Option<Point> {
    world
        .surfaces
        .iter()
        .any(|surface| {
            surface.id == leap.target && surface.origin == leap.origin && surface.contains(leap.to)
        })
        .then(|| jump_velocity(world, pet.feet, leap.to, JUMP_RISE))?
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
        sit_seconds: 0.8,
        poke_seconds: None,
        peek_seconds: None,
        props: [None; PropKind::COUNT],
        can_think: true,
        walk_yaw: 1.1519,
        ride: None,
        stretch: None,
        hesitate_seconds: None,
        rain: false,
        door: false,
        fidgets: [None; MAX_FIDGETS],
    };

    fn scene_opportunity(world: &World, pet: Critter) -> Critter {
        (1..100)
            .find_map(|seed| {
                let mut candidate = pet;
                candidate.prop_random = seed;
                candidate.prop_wait = 0.0;
                candidate.rest_age = 1.0;
                candidate.support_still = 1.0;
                let candidate = step(world, candidate, FRAME, Input::Free);
                candidate.scene_cue().is_some().then_some(candidate)
            })
            .expect("a seeded opportunity starts the eligible scene")
    }

    fn advance_scene(world: &World, mut pet: Critter, frames: u32) -> Critter {
        for _ in 0..frames {
            pet = step(world, pet, FRAME, Input::Free);
        }
        pet
    }

    /// Whole frames to reach `seconds` into a scene from one that started a frame ago.
    fn scene_frames(seconds: f64) -> u32 {
        (seconds / FRAME).round() as u32 - 1
    }

    #[test]
    fn rain_stays_on_the_ground_stops_before_the_downpour_and_cancels_on_input() {
        let world = World::new(SCREEN, &[]);
        let mut pet = naiwa(&world);
        pet.state = State::Idle(5.0);
        pet.body.rain = true;
        pet.body.props[PropKind::Umbrella as usize] = Some(PropMotion {
            seconds: 5.4,
            ..Default::default()
        });
        let started = scene_opportunity(&world, pet);
        assert_eq!(started.prop_phase().unwrap().kind, PropKind::Umbrella);
        assert_eq!(advance_scene(&world, started, 30).feet, started.feet);
        let running = advance_scene(&world, started, 120);
        assert!(running.feet.x > started.feet.x);
        // Stopped and relieved, before the cloud catches up.
        let relieved = advance_scene(&world, started, scene_frames(scene::RAIN_CATCH));
        assert_eq!(relieved.state.name(), "rain");
        let drenched = advance_scene(&world, started, scene_frames(scene::RAIN_DRENCH + 0.3));
        assert_eq!(drenched.state.name(), "rain-downpour");
        assert_eq!(relieved.feet, drenched.feet);
        assert_eq!(drenched.support(), Some(GROUND));
        assert!(
            (drenched.feet.x - started.feet.x - scene::RAIN_TRAVEL * world.body_height()).abs()
                < 1e-6
        );
        assert_eq!(advance_scene(&world, drenched, 18).feet, drenched.feet);
        let done = advance_scene(&world, started, scene_frames(scene::RAIN_END + 0.05));
        assert!(matches!(done.state, State::Idle(remaining) if remaining > 4.9));
        assert!(done.scene_cue().is_none());
        assert!(
            step(&world, running, FRAME, Input::Pressed)
                .scene_cue()
                .is_none()
        );
        assert!(
            step(&world, running, FRAME, Input::Hold(running.feet))
                .scene_cue()
                .is_none()
        );
        let narrow_view = Rect::from_origin_size(Point::default(), Point::new(210.0, 210.0));
        let mut changed = World::new(SCREEN, &[]);
        changed.prop_view = Some((narrow_view, 0.0));
        assert!(
            step(&changed, running, FRAME, Input::Free)
                .scene_cue()
                .is_none()
        );
        let surface = changed.at(GROUND, started.feet).unwrap();
        assert!(!scene::rain_room(
            &changed,
            surface,
            started.feet,
            drenched.feet.x
        ));
    }

    const ENTRY: Window = Window {
        id: 1,
        rect: Rect {
            left: 100.0,
            top: 520.0,
            right: 580.0,
            bottom: 840.0,
        },
    };
    const EXIT: Window = Window {
        id: 2,
        rect: Rect {
            left: 800.0,
            top: 430.0,
            right: 1_300.0,
            bottom: 810.0,
        },
    };

    fn portal_opportunity(world: &World) -> Critter {
        let mut pet = naiwa(world);
        pet.body.door = true;
        pet.feet = Point::new(230.0, ENTRY.rect.top);
        pet.attach(world.at(top_of(ENTRY), pet.feet).unwrap());
        pet.state = State::Idle(5.0);
        scene_opportunity(world, pet)
    }

    #[test]
    fn door_follows_the_window_then_transfers_only_while_blank() {
        let world = World::new(SCREEN, &[ENTRY, EXIT]);
        let started = portal_opportunity(&world);
        let moved = Window {
            rect: Rect {
                left: 125.0,
                right: 605.0,
                ..ENTRY.rect
            },
            ..ENTRY
        };
        let world = World::new(SCREEN, &[moved, EXIT]);
        let following = step(&world, started, FRAME, Input::Free);
        assert_eq!(following.feet.x, started.feet.x + 25.0);
        let closed = advance_scene(&world, following, scene_frames(scene::DOOR_DARK - 0.1) - 1);
        assert_eq!(closed.support(), Some(top_of(moved)));
        assert!(!closed.scene_cue().unwrap().visible);
        let blank = (scene::DOOR_TRANSFER + scene::DOOR_EXIT) * 0.5;
        let transferred = advance_scene(&world, following, scene_frames(blank) - 1);
        assert_eq!(transferred.support(), Some(top_of(EXIT)));
        let cue = transferred.scene_cue().unwrap();
        assert!(!cue.visible && cue.art.is_none());
        let finished = advance_scene(&world, following, scene_frames(scene::DOOR_END + 0.05) - 1);
        assert_eq!(finished.support(), Some(top_of(EXIT)));
        assert!(finished.scene_cue().is_none());
        assert!(world.at(top_of(EXIT), finished.feet).is_some());
    }

    #[test]
    fn door_rechecks_the_destination_and_returns_once_or_falls() {
        let world = World::new(SCREEN, &[ENTRY, EXIT]);
        let started = portal_opportunity(&world);
        let entry_only = World::new(SCREEN, &[ENTRY]);
        let blank = (scene::DOOR_TRANSFER + scene::DOOR_EXIT) * 0.5;
        let transferred = advance_scene(&world, started, scene_frames(blank));
        let fallback = step(&entry_only, transferred, FRAME, Input::Free);
        assert!(matches!(
            fallback.state,
            State::Door(Portal {
                returning: true,
                ..
            })
        ));
        assert!(!fallback.scene_cue().unwrap().visible);
        let back = scene::DOOR_END - scene::DOOR_DARK + 0.05;
        let finished = advance_scene(&entry_only, fallback, scene_frames(back));
        assert!(finished.scene_cue().is_none());
        assert_eq!(finished.support(), Some(top_of(ENTRY)));
        let visible = advance_scene(&world, started, scene_frames(scene::DOOR_EXIT + 0.5));
        assert!(visible.scene_cue().unwrap().visible);
        assert!(matches!(
            step(&entry_only, visible, FRAME, Input::Free).state,
            State::Fall(_)
        ));
        let neither = World::new(SCREEN, &[]);
        assert!(matches!(
            step(&neither, transferred, FRAME, Input::Free).state,
            State::Fall(_)
        ));
        let covered = Window {
            id: 3,
            rect: Rect {
                top: 380.0,
                bottom: 490.0,
                ..EXIT.rect
            },
        };
        let covered_world = World::new(SCREEN, &[covered, ENTRY, EXIT]);
        let State::Door(portal) = started.state else {
            unreachable!()
        };
        assert!(portal.exit.resolve(&covered_world).is_none());
        let dragged = Window {
            rect: Rect {
                left: 530.0,
                right: 1_030.0,
                ..EXIT.rect
            },
            ..EXIT
        };
        assert!(
            portal
                .exit
                .resolve(&World::new(SCREEN, &[ENTRY, dragged]))
                .is_none()
        );
        assert!(
            step(&world, started, FRAME, Input::Pressed)
                .scene_cue()
                .is_none()
        );
    }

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

    fn cola_pet(world: &World) -> Critter {
        let mut pet = naiwa(world);
        pet.body.props[PropKind::Cola as usize] = Some(PropMotion {
            seconds: 3.125,
            ..Default::default()
        });
        pet.body.poke_seconds = Some(0.5);
        pet
    }

    fn finish_ground_walk(world: &World, mut pet: Critter) -> Critter {
        pet.state = State::Walk {
            target: pet.feet.x + 1.0,
            wall: None,
        };
        let pet = step(world, pet, 0.1, Input::Free);
        assert!(pet.idle_after_ground_walk);
        pet
    }

    #[test]
    fn cola_plays_at_the_first_natural_opportunity_for_a_known_desktop_seed() {
        let world = World::with_size(SCREEN, &[], 0.75, crate::motion::PET_HEIGHT);
        let mut pet = Critter::new(&world, 1);
        pet.body = cola_pet(&world).body;
        pet.relocate(&world, pet.feet, true); // Actor initialization.
        let first = pet.prop_wait;
        let mut elapsed = 0.0;
        while pet.prop_phase().map(|phase| phase.elapsed).is_none() && elapsed < first + FRAME {
            pet = step(&world, pet, FRAME, Input::Free);
            elapsed += FRAME;
        }
        assert_eq!(pet.prop_phase().map(|phase| phase.elapsed), Some(0.0));
        assert!((elapsed - first).abs() < FRAME);
    }

    #[test]
    fn cola_timer_is_seeded_and_counts_only_free_activity_with_assets() {
        let world = World::new(SCREEN, &[]);
        let pet = cola_pet(&world);
        assert_eq!(pet.prop_wait, cola_pet(&world).prop_wait);
        assert_ne!(pet.prop_wait, Critter::new(&world, 43).prop_wait);
        assert!((240.0..=480.0).contains(&pet.prop_wait));
        let before_due = step(&world, pet, 119.0, Input::Free);
        assert!(before_due.prop_phase().map(|phase| phase.elapsed).is_none());
        assert_eq!(before_due.prop_wait, pet.prop_wait - 119.0);
        assert_eq!(before_due.prop_random, pet.prop_random);
        for activity in [Activity::Stay, Activity::Follow] {
            let inactive = step_with_activity(&world, pet, 300.0, Input::Free, activity, pet.feet);
            assert_eq!(inactive.prop_wait, pet.prop_wait);
            assert_eq!(inactive.prop_random, pet.prop_random);
        }
        for disabled_duration in [None, Some(0.0), Some(f64::NAN)] {
            let mut disabled = finish_ground_walk(&world, pet);
            disabled.body.props[PropKind::Cola as usize] =
                disabled_duration.map(|seconds| PropMotion {
                    seconds,
                    ..Default::default()
                });
            disabled.prop_wait = 0.1;
            disabled = step(&world, disabled, 300.0, Input::Free);
            assert!(disabled.prop_phase().map(|phase| phase.elapsed).is_none());
            assert_eq!(disabled.prop_wait, 0.1);
            assert_eq!(disabled.prop_random, pet.prop_random);
        }
    }

    #[test]
    fn a_due_round_waits_for_a_fitting_moment_then_gives_up_without_consuming() {
        let platform = Window {
            id: 3,
            rect: Rect::from_origin_size(Point::new(400.0, 450.0), Point::new(500.0, 300.0)),
        };
        let world = World::new(SCREEN, &[platform]);
        let mut initial = cola_pet(&world);
        initial.prop_wait = 0.1;
        // Due while nothing fits: the round stays open and draws nothing.
        let waiting = step(&world, initial, 0.1, Input::Free);
        assert!(waiting.prop_phase().is_none());
        assert_eq!(waiting.show_window, SHOW_WAIT);
        assert_eq!(waiting.prop_random, initial.prop_random);
        assert_eq!(
            waiting.random,
            step(&world, waiting, 0.0, Input::Free).random
        );
        let deck = waiting.deck().to_vec();
        assert_eq!(deck, [Show::Prop(PropKind::Cola)]);

        // The idle after a ground walk comes inside the wait, and the cola starts then.
        let mut walking = waiting;
        walking.state = State::Walk {
            target: walking.feet.x + 1.0,
            wall: None,
        };
        let idle = step(&world, walking, 0.1, Input::Free);
        assert!(idle.idle_after_ground_walk);
        assert!(idle.prop_phase().is_none());
        // It waits to stand still for a moment first.
        let mut active = idle;
        let mut steps = 0;
        while active.prop_phase().is_none() {
            active = step(&world, active, 0.1, Input::Free);
            steps += 1;
        }
        assert_eq!(steps, 4);
        assert_eq!(active.prop_phase().map(|phase| phase.elapsed), Some(0.0));
        assert_eq!(active.feet, idle.feet);
        assert_eq!(active.state.animation(), ("cola", false));
        assert_eq!(active.state.shadow(), 1.0);
        assert!(active.state.animated_at_refresh_rate());
        assert!(!active.state.holds_final_pose());
        assert_eq!(active.show_window, 0.0);
        assert!((240.0..=480.0).contains(&active.prop_wait));

        // Seated on a window top the cola never fits: after the wait the round is dropped
        // and the next one is timed, with the deck as it was.
        let mut on_top = idle;
        on_top.feet.y = platform.rect.top;
        on_top.attach(world.at(top_of(platform), on_top.feet).unwrap());
        on_top.state = State::Sit(60.0);
        let mut pet = on_top;
        let mut waited = 0.0;
        while pet.show_window > 0.0 {
            pet = step(&world, pet, 0.1, Input::Free);
            assert!(pet.prop_phase().is_none());
            waited += 0.1;
        }
        assert!((waited - SHOW_WAIT).abs() < 0.15, "{waited}");
        assert!((240.0..=480.0).contains(&pet.prop_wait));
        assert_ne!(pet.prop_random, on_top.prop_random);
        assert_eq!(pet.deck(), deck);
        assert_eq!(pet.support(), on_top.support());

        // A round that comes due during a show waits for it to finish.
        let mut overlap = active;
        overlap.prop_wait = 0.125;
        overlap = step(&world, overlap, 0.125, Input::Free);
        assert_eq!(overlap.prop_phase().map(|phase| phase.elapsed), Some(0.125));
        assert_eq!(overlap.show_window, SHOW_WAIT);
        assert!(matches!(
            step(&world, overlap, 3.0, Input::Free).state,
            State::Idle(_)
        ));
    }

    #[test]
    fn cola_resumes_the_same_idle_and_subsequent_seeded_route() {
        let window = Window {
            id: 3,
            rect: Rect::from_origin_size(Point::new(500.0, 420.0), Point::new(300.0, 520.0)),
        };
        let world = World::new(SCREEN, &[window]);
        let mut idle = finish_ground_walk(&world, cola_pet(&world));
        idle.rest_age = SETTLED;
        idle.special_cooldown = 5.0;
        idle.prop_wait = 0.1;
        let mut baseline = idle;
        baseline.body.props[PropKind::Cola as usize] = None;
        let State::Idle(remaining) = idle.state else {
            panic!("ground walk ended without idle")
        };
        let active = step(&world, idle, 0.1, Input::Free);
        assert_eq!(active.prop_phase().map(|phase| phase.elapsed), Some(0.0));
        let mut after = step(&world, active, 3.125, Input::Free);
        assert!(matches!(after.state, State::Idle(value) if value == remaining));
        assert_eq!(after.special_cooldown, baseline.special_cooldown);
        assert_eq!(after.random, baseline.random);
        for _ in 0..3600 {
            after = step(&world, after, FRAME, Input::Free);
            baseline = step(&world, baseline, FRAME, Input::Free);
            assert_eq!(after.state.name(), baseline.state.name());
            assert_eq!(after.feet, baseline.feet);
            assert_eq!(after.support(), baseline.support());
            assert_eq!(after.favorite_window, baseline.favorite_window);
            assert_eq!(after.random, baseline.random);
        }
    }

    #[test]
    fn cola_interruptions_preserve_existing_inputs_and_cannot_resume_the_clip() {
        let world = World::new(SCREEN, &[]);
        let mut idle = finish_ground_walk(&world, cola_pet(&world));
        idle.rest_age = SETTLED;
        idle.prop_wait = 0.1;
        // A press holds a due show back without dropping the round; it starts once the
        // pet has stood still again.
        let blocked = step(&world, idle, 0.1, Input::Pressed);
        assert!(matches!(blocked.state, State::Idle(_)));
        assert!(blocked.prop_phase().is_none());
        assert_eq!(blocked.show_window, SHOW_WAIT);
        let mut resumed = blocked;
        for _ in 0..4 {
            resumed = step(&world, resumed, 0.1, Input::Free);
        }
        assert_eq!(resumed.prop_phase().map(|phase| phase.elapsed), Some(0.0));

        let active = step(&world, idle, 0.1, Input::Free);
        assert_eq!(active.prop_phase().map(|phase| phase.elapsed), Some(0.0));
        for (input, expected) in [
            (Input::Pressed, "idle"),
            (Input::Poke(active.feet.x), "poke"),
            (Input::Hold(active.feet), "held"),
            (
                Input::Release {
                    feet: active.feet,
                    velocity: Point::new(100.0, -350.0),
                },
                "fall",
            ),
        ] {
            let cancelled = step(&world, active, 0.1, input);
            assert_eq!(cancelled.state.name(), expected);
            assert!(
                step(&world, cancelled, FRAME, Input::Free)
                    .prop_phase()
                    .map(|phase| phase.elapsed)
                    .is_none()
            );
        }
        let stay = step_with_activity(
            &world,
            active,
            FRAME,
            Input::Free,
            Activity::Stay,
            active.feet,
        );
        assert!(matches!(stay.state, State::Sit(_)));
        assert!(
            step(&world, stay, FRAME, Input::Free)
                .prop_phase()
                .map(|phase| phase.elapsed)
                .is_none()
        );
        let mut relocated = active;
        relocated.relocate(&world, active.feet + Point::new(10.0, 0.0), true);
        assert!(
            step(&world, relocated, FRAME, Input::Free)
                .prop_phase()
                .map(|phase| phase.elapsed)
                .is_none()
        );

        let mut unsupported = World::new(SCREEN, &[]);
        unsupported.surfaces.clear();
        let falling = step(&unsupported, active, FRAME, Input::Free);
        assert!(matches!(falling.state, State::Fall(_)));
        assert!(
            step(&world, falling, FRAME, Input::Free)
                .prop_phase()
                .map(|phase| phase.elapsed)
                .is_none()
        );
    }

    fn ready_magnifier(world: &World, window: Window, x: f64, facing: f32) -> Critter {
        let mut pet = naiwa(world);
        pet.body.props[PropKind::Magnifier as usize] = Some(PropMotion {
            seconds: 2.8,
            sweep: crate::prop::Sweep {
                min: [-23.0, 0.0, -27.0],
                max: [31.0, 140.0, 47.0],
            },
            dip: None,
        });
        pet.feet = Point::new(x, window.rect.top);
        pet.attach(world.at(top_of(window), pet.feet).unwrap());
        pet.facing = facing;
        pet.rest_age = 0.5;
        pet.prop_wait = 0.01;
        pet
    }

    #[test]
    fn magnifier_requires_a_settled_stance_and_one_clear_visible_span() {
        let wide = Window {
            id: 8,
            rect: Rect::from_origin_size(Point::new(400.0, 420.0), Point::new(300.0, 450.0)),
        };
        let narrow = Window {
            rect: Rect {
                right: 453.0,
                ..wide.rect
            },
            ..wide
        };
        let edge = Window {
            rect: Rect {
                left: -200.0,
                right: 110.0,
                ..wide.rect
            },
            ..wide
        };
        for size in [0.75, 1.0, 1.25] {
            for facing in [-1.0, 1.0] {
                for (window, x, fits) in [
                    (wide, 550.0, true),
                    (narrow, 428.0, false),
                    (edge, 98.0, false),
                ] {
                    let world =
                        World::with_size(SCREEN, &[window], size, crate::motion::PET_HEIGHT);
                    let pet = ready_magnifier(&world, window, x, facing);
                    let next = step(&world, pet, FRAME, Input::Free);
                    assert_eq!(
                        next.prop_phase().map(|phase| phase.kind),
                        fits.then_some(PropKind::Magnifier)
                    );
                    let mut just_stopped = pet;
                    just_stopped.rest_age = 0.0;
                    assert!(
                        step(&world, just_stopped, FRAME, Input::Free)
                            .prop_phase()
                            .is_none()
                    );
                    let mut ground = pet;
                    ground.relocate(&world, pet.feet, true);
                    assert!(
                        step(&world, ground, FRAME, Input::Free)
                            .prop_phase()
                            .is_none()
                    );
                }
            }
        }
    }

    #[test]
    fn magnifier_follows_its_support_and_cancels_before_resuming_activity() {
        let window = Window {
            id: 8,
            rect: Rect::from_origin_size(Point::new(400.0, 420.0), Point::new(300.0, 450.0)),
        };
        let world = World::new(SCREEN, &[window]);
        let pet = ready_magnifier(&world, window, 550.0, 1.0);
        let active = step(&world, pet, FRAME, Input::Free);
        assert_eq!(
            active.prop_phase().map(|phase| phase.kind),
            Some(PropKind::Magnifier)
        );
        let shift = Point::new(30.0, 25.0);
        let moved = Window {
            rect: Rect::from_origin_size(Point::new(430.0, 445.0), Point::new(300.0, 450.0)),
            ..window
        };
        let moved_world = World::new(SCREEN, &[moved]);
        let next = step(&moved_world, active, FRAME, Input::Free);
        assert_eq!(next.feet, active.feet + shift);
        assert_eq!(next.prop_phase().map(|phase| phase.elapsed), Some(FRAME));
        let cover = Window {
            id: 9,
            rect: Rect::from_origin_size(Point::new(601.0, 410.0), Point::new(50.0, 70.0)),
        };
        let blocked = step(
            &World::new(SCREEN, &[cover, moved]),
            next,
            FRAME,
            Input::Free,
        );
        assert!(matches!(blocked.state, State::Idle(_)));
        assert_eq!(blocked.support(), active.support());
        assert!(
            step(&moved_world, blocked, FRAME, Input::Free)
                .prop_phase()
                .is_none()
        );
        let falling = step(&World::new(SCREEN, &[]), next, FRAME, Input::Free);
        assert!(matches!(falling.state, State::Fall(_)));
        assert_eq!(falling.support(), None);
    }

    #[test]
    fn umbrella_checks_both_screen_edges_headroom_and_the_existing_viewport() {
        use crate::prop::Sweep;

        for size in [0.75, 1.0, 1.25] {
            let world = World::with_size(SCREEN, &[], size, crate::motion::PET_HEIGHT);
            for facing in [-1.0, 1.0] {
                let mut pet = naiwa(&world);
                pet.body.props[PropKind::Umbrella as usize] = Some(PropMotion {
                    seconds: 3.7,
                    sweep: Sweep {
                        min: [-95.0, 0.0, -80.0],
                        max: [125.0, 209.0, 62.0],
                    },
                    dip: None,
                });
                pet.rest_age = 0.8;
                pet.prop_wait = 0.01;
                pet.facing = facing;
                assert_eq!(
                    step(&world, pet, FRAME, Input::Free)
                        .prop_phase()
                        .map(|phase| phase.kind),
                    Some(PropKind::Umbrella)
                );
                for x in [world.bounds.left, world.bounds.right] {
                    let mut edge = pet;
                    edge.feet.x = x;
                    assert!(
                        step(&world, edge, FRAME, Input::Free)
                            .prop_phase()
                            .is_none()
                    );
                }
                let mut clipped = World::with_size(SCREEN, &[], size, crate::motion::PET_HEIGHT);
                clipped.prop_view = Some((
                    Rect {
                        top: pet.feet.y - 200.0 * size,
                        ..SCREEN
                    },
                    pet.yaw(REST_YAW),
                ));
                assert!(
                    step(&clipped, pet, FRAME, Input::Free)
                        .prop_phase()
                        .is_none()
                );
                let shallow = World::with_size(
                    Rect {
                        top: SCREEN.bottom - 197.0 * size,
                        ..SCREEN
                    },
                    &[],
                    size,
                    crate::motion::PET_HEIGHT,
                );
                assert!(
                    step(&shallow, pet, FRAME, Input::Free)
                        .prop_phase()
                        .is_none()
                );
            }
        }
    }

    #[test]
    fn umbrella_rechecks_room_after_a_scale_change_without_relocating_the_pet() {
        let world = World::new(SCREEN, &[]);
        let mut pet = naiwa(&world);
        pet.body.props[PropKind::Umbrella as usize] = Some(PropMotion {
            seconds: 3.7,
            sweep: crate::prop::Sweep {
                min: [-70.0, 0.0, -20.0],
                max: [70.0, 209.0, 20.0],
            },
            dip: None,
        });
        pet.rest_age = 0.8;
        pet.prop_wait = 0.01;
        let active = step(&world, pet, FRAME, Input::Free);
        assert!(active.prop_phase().is_some());
        let mut scaled = World::with_size(SCREEN, &[], 1.25, crate::motion::PET_HEIGHT);
        scaled.prop_view = Some((
            Rect {
                top: pet.feet.y - 240.0,
                ..SCREEN
            },
            pet.yaw(REST_YAW),
        ));
        let after = step(&scaled, active, FRAME, Input::Free);
        assert!(matches!(after.state, State::Idle(_)));
        assert_eq!(after.feet, active.feet);
        assert!(
            step(&world, after, FRAME, Input::Free)
                .prop_phase()
                .is_none()
        );
    }

    fn test_motion(seconds: f64) -> Option<PropMotion> {
        Some(PropMotion {
            seconds,
            ..Default::default()
        })
    }

    #[test]
    fn fan_waits_for_the_sit_pose_and_resumes_the_exact_remaining_rest() {
        let world = World::new(SCREEN, &[]);
        let mut pet = naiwa(&world);
        pet.body.props[PropKind::Fan as usize] = test_motion(2.7);
        pet.state = State::Sit(9.5);
        pet.prop_wait = 0.01;
        let moving = step(&world, pet, FRAME, Input::Free);
        assert!(matches!(moving.state, State::Sit(_)));
        assert!(moving.prop_phase().is_none());

        pet.rest_age = pet.body.sit_seconds;
        let stay = step_with_activity(&world, pet, FRAME, Input::Free, Activity::Stay, pet.feet);
        assert!(stay.prop_phase().is_none());
        let active = step(&world, pet, FRAME, Input::Free);
        assert_eq!(
            active.prop_phase().map(|phase| phase.kind),
            Some(PropKind::Fan)
        );
        assert_eq!(active.feet, pet.feet);
        let done = step(&world, active, 2.7, Input::Free);
        assert!(matches!(done.state, State::Seated(9.5)));
        assert_eq!(done.feet, active.feet);
        let pressed = step(&world, active, FRAME, Input::Pressed);
        assert!(matches!(pressed.state, State::Seated(_)));
        assert!(pressed.prop_phase().is_none());
    }

    #[test]
    fn handkerchief_reads_only_the_first_idle_after_a_completed_climb() {
        let window = Window {
            id: 8,
            rect: Rect::from_origin_size(Point::new(400.0, 420.0), Point::new(450.0, 660.0)),
        };
        let world = World::new(SCREEN, &[window]);
        let mut pet = naiwa(&world);
        pet.body = crate::model::Asset::load_bundled_body().unwrap().pet.body;
        pet.body.props[PropKind::Handkerchief as usize] = test_motion(3.7);
        let wall = world
            .surfaces
            .iter()
            .copied()
            .find(|surface| surface.id.edge == Edge::Left)
            .unwrap();
        pet.feet.y = wall.end;
        attach_to_wall(&world, &mut pet, wall);
        pet.prop_wait = FRAME;
        let on_wall = step(&world, pet, FRAME, Input::Free);
        assert!(matches!(on_wall.state, State::Climb(_)));
        assert!(on_wall.prop_phase().is_none());
        pet = on_wall;
        for _ in 0..480 {
            if matches!(pet.state, State::Idle(_)) {
                break;
            }
            pet = step(&world, pet, FRAME, Input::Free);
        }
        assert!(pet.idle_after_climb);
        assert_eq!(pet.support(), Some(top_of(window)));
        let mut eligible = pet;
        eligible.rest_age = 0.4;
        eligible.prop_wait = FRAME;
        let active = step(&world, eligible, FRAME, Input::Free);
        assert_eq!(
            active.prop_phase().map(|phase| phase.kind),
            Some(PropKind::Handkerchief)
        );
        let missing = step(&World::new(SCREEN, &[]), active, FRAME, Input::Free);
        assert!(matches!(missing.state, State::Fall(_)));
        assert!(missing.prop_phase().is_none());

        pet.state = State::Idle(FRAME * 0.5);
        pet = step(&world, pet, FRAME, Input::Free);
        assert!(!pet.idle_after_climb);
        pet.idle();
        pet.rest_age = 0.4;
        pet.prop_wait = FRAME;
        assert!(step(&world, pet, FRAME, Input::Free).prop_phase().is_none());

        for (state, tossed) in [
            (
                State::Jump {
                    velocity: Point::default(),
                    wall: None,
                },
                false,
            ),
            (State::Fall(Point::default()), false),
            (State::Fall(Point::default()), true),
        ] {
            let mut landing = pet;
            landing.attachment = None;
            landing.state = state;
            landing.tossed = tossed;
            landing.feet = Point::new(550.0, window.rect.top - 5.0);
            for _ in 0..300 {
                landing = step(&world, landing, FRAME, Input::Free);
                assert!(!landing.idle_after_climb);
                if matches!(landing.state, State::Idle(_)) {
                    break;
                }
            }
            assert!(matches!(landing.state, State::Idle(_)));
            landing.rest_age = 0.4;
            landing.prop_wait = FRAME;
            assert!(
                step(&world, landing, FRAME, Input::Free)
                    .prop_phase()
                    .is_none()
            );
        }
    }

    #[test]
    fn a_due_round_plays_the_first_fitting_show_in_the_deck_once() {
        let world = World::new(SCREEN, &[]);
        let mut pet = finish_ground_walk(&world, cola_pet(&world));
        pet.body.props[PropKind::Umbrella as usize] = test_motion(3.6);
        // Fishing needs a window corner, so it never fits here.
        pet.body.props[PropKind::Fishing as usize] = test_motion(3.6);
        pet.rest_age = 0.7;
        pet.prop_wait = FRAME;
        let mut selected = [false; PropKind::COUNT];
        for seed in 0..16 {
            pet.deck = Deck::new(seed);
            let mut dealt = pet.deck;
            dealt.deal(pet.shows());
            let first = *dealt
                .cards()
                .iter()
                .find(|show| **show != Show::Prop(PropKind::Fishing))
                .unwrap();
            let active = step(&world, pet, FRAME, Input::Free);
            let phase = active.prop_phase().unwrap();
            assert_eq!(first, Show::Prop(phase.kind));
            assert_eq!(active.deck().last(), Some(&first));
            selected[phase.kind as usize] = true;
            assert_eq!(active.random, pet.random);
            assert_eq!(active.show_window, 0.0);
            assert!(
                step(&world, active, 4.0, Input::Free)
                    .prop_phase()
                    .is_none()
            );
        }
        assert!(selected[PropKind::Cola as usize] && selected[PropKind::Umbrella as usize]);
        assert!(!selected[PropKind::Fishing as usize]);
    }

    #[test]
    fn a_show_that_never_fits_keeps_its_place_and_goes_first_once_it_does() {
        let window = sill(5, 500.0, 420.0, 400.0);
        let world = World::new(SCREEN, &[window]);
        let mut pet = finish_ground_walk(&world, cola_pet(&world));
        pet.body.props[PropKind::Umbrella as usize] = test_motion(3.6);
        pet.body.props[PropKind::Magnifier as usize] = test_motion(3.6);
        pet.rest_age = 0.7;
        // A seed that deals the magnifier, which needs a window top, before the others.
        let seed = (0..64)
            .find(|&seed| {
                let mut deck = Deck::new(seed);
                deck.deal(pet.shows());
                deck.cards()[0] == Show::Prop(PropKind::Magnifier)
            })
            .unwrap();
        pet.deck = Deck::new(seed);
        let mut played = Vec::new();
        for _ in 0..4 {
            pet.prop_wait = FRAME;
            let active = step(&world, pet, FRAME, Input::Free);
            let kind = active.prop_phase().unwrap().kind;
            played.push(kind);
            assert_eq!(active.deck()[0], Show::Prop(PropKind::Magnifier));
            pet.deck = active.deck;
            pet.prop_random = active.prop_random;
        }
        // On the ground the other two alternate, never twice in a row.
        assert!(!played.contains(&PropKind::Magnifier));
        assert!(
            played.windows(2).all(|pair| pair[0] != pair[1]),
            "{played:?}"
        );
        // Up on a roomy sill it is first in line.
        let mut perched = settled_on(&world, window, 700.0);
        perched.body = pet.body;
        perched.deck = pet.deck;
        perched.prop_wait = FRAME;
        let active = step(&world, perched, FRAME, Input::Free);
        assert_eq!(
            active.prop_phase().map(|phase| phase.kind),
            Some(PropKind::Magnifier)
        );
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
                let (velocity, _) = choose_jump(&jumping, &mut pet, ground).unwrap();
                let intended = jumps(&jumping, &pet, ground)
                    .into_iter()
                    .find(|(_, candidate, _)| *candidate == velocity)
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
        // Lying down is rare and spaced ten minutes apart; this seed lies once.
        let mut pet = Critter::new(&world, 43);
        pet.body = NAIWA;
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
                candidate.unit_random() >= LIE_ROLL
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
            for (_, velocity, _) in jumps(&world, &pet, origin) {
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
        // Five rests in a row on one top can outlast the limit; about one seed in eight
        // draws that, so these are seeds known to stay clear of it.
        for seed in [42, 7, 13] {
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

    // M16: the window theater.

    const RIDE: Ride = Ride {
        seconds: 1.4,
        hold: 0.5,
    };

    fn sill(id: u32, left: f64, top: f64, width: f64) -> Window {
        Window {
            id,
            rect: Rect::from_origin_size(Point::new(left, top), Point::new(width, 430.0)),
        }
    }

    fn settled_on(world: &World, window: Window, x: f64) -> Critter {
        let mut pet = naiwa(world);
        pet.feet = Point::new(x, window.rect.top);
        pet.attach(world.at(top_of(window), pet.feet).unwrap());
        pet.state = State::Idle(5.0);
        pet.rest_age = 1.0;
        pet.support_still = 1.0;
        pet.prop_wait = 1e6;
        pet
    }

    /// Steps once on a world where `window` has moved by `shift` from `x`.
    fn carried(pet: Critter, window: Window, x: f64, y: f64, input: Input) -> Critter {
        let moved = sill(window.id, x, y, window.rect.right - window.rect.left);
        step(&World::new(SCREEN, &[moved]), pet, FRAME, input)
    }

    #[test]
    fn a_settled_pet_braces_once_while_its_window_is_carried_sideways() {
        let window = sill(5, 400.0, 420.0, 400.0);
        let world = World::new(SCREEN, &[window]);
        let mut pet = settled_on(&world, window, 600.0);
        pet.body.ride = Some(RIDE);
        // Standing still on a still window: nothing happens.
        let quiet = step(&world, pet, FRAME, Input::Free);
        assert!(matches!(quiet.state, State::Idle(_)));

        let mut x = window.rect.left;
        let mut riding = pet;
        for frame in 0..120 {
            x += 3.0;
            riding = carried(riding, window, x, window.rect.top, Input::Free);
            assert_eq!(riding.feet.x, 600.0 + x - window.rect.left);
            assert_eq!(riding.support(), Some(top_of(window)));
            let State::Ride { phase, rest } = riding.state else {
                panic!("frame {frame}: {:?}", riding.state);
            };
            assert!(matches!(rest, PropRest::Idle(5.0)));
            // Opens the arms, then holds them out however long the move lasts.
            assert!(phase <= RIDE.hold);
            assert_eq!(riding.ride_holding(), phase == RIDE.hold);
            assert!(riding.state.animated_at_refresh_rate());
            assert_eq!(riding.state.shadow(), 1.0);
            assert_eq!(riding.state.animation(), ("ride", false));
        }
        assert!(riding.ride_holding());
        // The window settles: the arms close and the same idle resumes.
        let moved = World::new(SCREEN, &[sill(5, x, window.rect.top, 400.0)]);
        // Once closing, a new nudge neither reopens nor parks the arms.
        let mut closing = riding;
        for _ in 0..30 {
            closing = step(&moved, closing, FRAME, Input::Free);
        }
        let State::Ride { phase, .. } = closing.state else {
            panic!("{:?}", closing.state);
        };
        assert!(phase > RIDE.hold);
        let nudged = carried(closing, window, x + 3.0, window.rect.top, Input::Free);
        assert!(matches!(nudged.state, State::Ride { phase: next, .. } if next > phase));
        assert!(!nudged.ride_holding());
        let mut frames = 0;
        while matches!(riding.state, State::Ride { .. }) {
            riding = step(&moved, riding, FRAME, Input::Free);
            frames += 1;
            assert!(frames < 120, "the ride never ended");
        }
        let expected = (RIDE_SETTLE + RIDE.seconds - RIDE.hold) / FRAME;
        assert!(
            (f64::from(frames) - expected).abs() <= 2.0,
            "{frames} frames"
        );
        assert!(matches!(riding.state, State::Idle(5.0)));
        assert!(!riding.ride_holding());
        // A still window never re-triggers it; the next move is a new reaction.
        for _ in 0..60 {
            riding = step(&moved, riding, FRAME, Input::Free);
            assert!(matches!(riding.state, State::Idle(_)));
        }
        let again = carried(riding, window, x - 4.0, window.rect.top, Input::Free);
        assert!(matches!(again.state, State::Ride { phase: 0.0, .. }));
    }

    #[test]
    fn a_ride_needs_a_settled_pet_a_sideways_move_and_a_clip() {
        let window = sill(5, 400.0, 420.0, 400.0);
        let world = World::new(SCREEN, &[window]);
        let mut pet = settled_on(&world, window, 600.0);
        pet.body.ride = Some(RIDE);
        let sideways = |pet| carried(pet, window, 404.0, 420.0, Input::Free);
        assert!(matches!(sideways(pet).state, State::Ride { .. }));

        let mut no_clip = pet;
        no_clip.body.ride = None;
        let mut just_arrived = pet;
        just_arrived.rest_age = 0.1;
        let mut sitting = pet;
        sitting.state = State::Sit(6.0);
        for pet in [no_clip, just_arrived, sitting] {
            assert!(!matches!(sideways(pet).state, State::Ride { .. }));
        }
        assert!(!matches!(
            carried(pet, window, 401.0, 410.0, Input::Free).state,
            State::Ride { .. }
        ));
        for activity in [Activity::Stay, Activity::Follow] {
            let moved = World::new(SCREEN, &[sill(5, 404.0, 420.0, 400.0)]);
            let other = step_with_activity(&moved, pet, FRAME, Input::Free, activity, pet.feet);
            assert!(!matches!(other.state, State::Ride { .. }));
        }
        // A pet that was not yet settled when the move began sits out the rest of it.
        let mut late = just_arrived;
        let mut x = 400.0;
        for _ in 0..90 {
            x += 2.0;
            late = carried(late, window, x, 420.0, Input::Free);
            assert!(!matches!(late.state, State::Ride { .. }));
        }
        // The ground never carries the pet.
        let mut grounded = pet;
        grounded.relocate(&world, Point::new(200.0, SCREEN.bottom), true);
        grounded.state = State::Idle(5.0);
        grounded.rest_age = 1.0;
        let shifted = World::new(
            Rect {
                left: SCREEN.left + 4.0,
                right: SCREEN.right + 4.0,
                ..SCREEN
            },
            &[window],
        );
        assert!(!matches!(
            step(&shifted, grounded, FRAME, Input::Free).state,
            State::Ride { .. }
        ));
    }

    #[test]
    fn a_ride_ends_at_once_for_gestures_lost_support_and_fast_drags() {
        let window = sill(5, 400.0, 420.0, 400.0);
        let world = World::new(SCREEN, &[window]);
        let mut pet = settled_on(&world, window, 600.0);
        pet.body.ride = Some(RIDE);
        pet.body.poke_seconds = Some(0.5);
        let riding = carried(pet, window, 406.0, 420.0, Input::Free);
        assert!(matches!(riding.state, State::Ride { .. }));
        for (input, expected) in [
            (Input::Pressed, "idle"),
            (Input::Poke(riding.feet.x), "poke"),
            (Input::Hold(riding.feet), "held"),
        ] {
            let stopped = carried(riding, window, 409.0, 420.0, input);
            assert_eq!(stopped.state.name(), expected);
            // Nothing resumes it while the same move goes on.
            let next = carried(stopped, window, 412.0, 420.0, Input::Free);
            assert!(!matches!(next.state, State::Ride { .. }));
        }
        let mut paused = riding;
        paused.cancel_prop(); // The shared pause and hide path.
        assert!(matches!(paused.state, State::Idle(5.0)));
        // Dragged away too fast to follow, the pet drops; under it again, it lands at once.
        let fast = carried(riding, window, 406.0 + 300.0, 420.0, Input::Free);
        assert!(matches!(fast.state, State::Fall(_)));
        let caught = carried(
            riding,
            window,
            406.0 + MAX_WINDOW_SHIFT + 1.0,
            420.0,
            Input::Free,
        );
        assert!(matches!(caught.state, State::Land(_)));
        let gone = step(&World::new(SCREEN, &[]), riding, FRAME, Input::Free);
        assert!(matches!(gone.state, State::Fall(_)));
        let cover = Window {
            id: 6,
            rect: Rect::from_origin_size(Point::new(500.0, 300.0), Point::new(300.0, 200.0)),
        };
        let moved = sill(5, 409.0, 420.0, 400.0);
        let covered = step(
            &World::new(SCREEN, &[cover, moved]),
            riding,
            FRAME,
            Input::Free,
        );
        assert!(matches!(covered.state, State::Fall(_)));
        let stay = step_with_activity(
            &World::new(SCREEN, &[moved]),
            riding,
            FRAME,
            Input::Free,
            Activity::Stay,
            riding.feet,
        );
        assert!(matches!(stay.state, State::Sit(_)));
    }

    fn stretch_motion(top: f64) -> Option<PropMotion> {
        Some(PropMotion {
            seconds: 1.9,
            sweep: crate::prop::Sweep {
                min: [-60.0, 0.0, -40.0],
                max: [60.0, top, 40.0],
            },
            dip: None,
        })
    }

    fn lying(world: &World) -> Critter {
        let mut pet = naiwa(world);
        pet.body.stretch = stretch_motion(190.0);
        pet.state = State::Lie(0.2);
        pet.natural_rest = true;
        pet
    }

    fn rest_until_up(
        world: &World,
        mut pet: Critter,
        input: impl Fn(u32) -> Input,
    ) -> Vec<&'static str> {
        let mut names = vec![pet.state.name()];
        for frame in 0..600 {
            pet = step(world, pet, FRAME, input(frame));
            if names.last() != Some(&pet.state.name()) {
                names.push(pet.state.name());
            }
            if matches!(pet.state, State::Idle(_)) {
                return names;
            }
        }
        panic!("never got up: {names:?}");
    }

    #[test]
    fn getting_up_on_its_own_ends_in_one_stretch_in_place() {
        let world = World::new(SCREEN, &[]);
        let pet = lying(&world);
        assert_eq!(
            rest_until_up(&world, pet, |_| Input::Free),
            ["lie", "rise", "stretch", "idle"]
        );
        let mut stretching = pet;
        while !matches!(stretching.state, State::Stretch(_)) {
            stretching = step(&world, stretching, FRAME, Input::Free);
        }
        assert_eq!(stretching.feet, pet.feet);
        assert_eq!(stretching.state.animation(), ("stretch", false));
        assert!(stretching.state.animated_at_refresh_rate());
        assert_eq!(stretching.yaw(1.0), stretching.facing * REST_YAW);
        let mut frames = 0;
        while matches!(stretching.state, State::Stretch(_)) {
            stretching = step(&world, stretching, FRAME, Input::Free);
            assert_eq!(stretching.feet, pet.feet);
            frames += 1;
        }
        assert!(
            (f64::from(frames) * FRAME - 1.9).abs() <= 1.5 * FRAME,
            "{frames}"
        );
        // A pressed stretch stops for good.
        let mut pressed = pet;
        while !matches!(pressed.state, State::Stretch(_)) {
            pressed = step(&world, pressed, FRAME, Input::Free);
        }
        pressed = step(&world, pressed, FRAME, Input::Pressed);
        assert!(matches!(pressed.state, State::Idle(_)));
        assert!(!matches!(
            step(&world, pressed, FRAME, Input::Free).state,
            State::Stretch(_)
        ));
    }

    #[test]
    fn an_interrupted_rest_or_low_ceiling_gets_up_without_stretching() {
        let world = World::new(SCREEN, &[]);
        let pet = lying(&world);
        // Pressed while lying or getting up, or paused, the rest is no longer its own.
        for pressed_at in [2, 20, 60] {
            let names = rest_until_up(&world, pet, |frame| {
                if frame == pressed_at {
                    Input::Pressed
                } else {
                    Input::Free
                }
            });
            assert!(!names.contains(&"stretch"), "{names:?}");
        }
        let mut paused = pet;
        paused.cancel_prop();
        assert!(!rest_until_up(&world, paused, |_| Input::Free).contains(&"stretch"));
        let mut chosen = pet;
        chosen.natural_rest = false;
        assert!(!rest_until_up(&world, chosen, |_| Input::Free).contains(&"stretch"));
        let mut no_clip = pet;
        no_clip.body.stretch = None;
        assert!(!rest_until_up(&world, no_clip, |_| Input::Free).contains(&"stretch"));
        // Without the headroom for raised arms it skips the stretch, not the getting up.
        let low = World::new(
            Rect {
                top: SCREEN.bottom - 185.0,
                ..SCREEN
            },
            &[],
        );
        let mut cramped = pet;
        cramped.relocate(&low, pet.feet, true);
        cramped.state = State::Lie(0.2);
        cramped.natural_rest = true;
        assert_eq!(
            rest_until_up(&low, cramped, |_| Input::Free),
            ["lie", "rise", "idle"]
        );
        // Only a rest chosen while roaming counts as its own.
        let mut roaming = naiwa(&world);
        roaming.body.stretch = stretch_motion(190.0);
        for seed in 0..400 {
            roaming.random = seed;
            roaming.natural_rest = false;
            roaming.state = State::Idle(0.0);
            let ground = world.at(GROUND, roaming.feet).unwrap();
            choose_activity(&world, &mut roaming, ground);
            assert_eq!(roaming.natural_rest, matches!(roaming.state, State::Lie(_)));
        }
    }

    fn neighbors() -> (Window, Window) {
        (sill(1, 300.0, 520.0, 260.0), sill(2, 640.0, 470.0, 300.0))
    }

    fn hesitating(world: &World, from: Window, to: Window) -> Critter {
        let mut pet = settled_on(world, from, from.rect.right - 20.0);
        pet.body.hesitate_seconds = Some(0.8);
        let origin = world.at(top_of(from), pet.feet).unwrap();
        let (_, velocity, leap) = jumps(world, &pet, origin)
            .into_iter()
            .find(|(_, _, leap)| leap.target == top_of(to))
            .unwrap();
        pet.face(velocity.x);
        pet.state = State::Hesitate {
            remaining: 0.8,
            leap,
        };
        pet
    }

    #[test]
    fn a_hesitation_precedes_only_jumps_to_another_window() {
        let (from, to) = neighbors();
        let world = World::new(SCREEN, &[from, to]);
        let mut seen = [0; 2];
        for seed in 0..400 {
            let mut pet = settled_on(&world, from, from.rect.right - 1.0);
            pet.body.hesitate_seconds = Some(0.8);
            pet.random = seed;
            let origin = world.at(top_of(from), pet.feet).unwrap();
            let mut plain = pet;
            plain.body.hesitate_seconds = None;
            choose_activity(&world, &mut pet, origin);
            choose_activity(&world, &mut plain, origin);
            assert_eq!(pet.random, plain.random);
            assert_eq!(pet.special_cooldown, plain.special_cooldown);
            match (pet.state, plain.state) {
                (State::Hesitate { remaining, leap }, State::Jump { velocity, .. }) => {
                    assert_eq!(remaining, 0.8);
                    assert_eq!(leap.target, top_of(to));
                    assert_eq!(pet.support(), Some(top_of(from)));
                    assert_eq!(
                        jump_velocity(&world, pet.feet, leap.to, JUMP_RISE),
                        Some(velocity)
                    );
                    assert_eq!(f64::from(pet.facing), velocity.x.signum());
                    seen[0] += 1;
                }
                (State::Jump { velocity, .. }, State::Jump { velocity: same, .. }) => {
                    assert_eq!(velocity, same);
                    let target = jumps(&world, &plain, origin)
                        .into_iter()
                        .find(|(_, candidate, _)| *candidate == velocity)
                        .unwrap()
                        .2
                        .target;
                    assert_eq!(target, GROUND);
                    seen[1] += 1;
                }
                (a, b) => assert_eq!(a.name(), b.name()),
            }
        }
        assert!(seen[0] > 0 && seen[1] > 0, "{seen:?}");
        // From the ground, a jump up onto a window goes straight away.
        let mut grounded = naiwa(&world);
        grounded.body.hesitate_seconds = Some(0.8);
        for seed in 0..200 {
            grounded.random = seed;
            grounded.state = State::Idle(0.0);
            let ground = world.at(GROUND, grounded.feet).unwrap();
            choose_activity(&world, &mut grounded, ground);
            assert!(!matches!(grounded.state, State::Hesitate { .. }));
        }
    }

    #[test]
    fn a_hesitation_jumps_only_if_the_target_is_still_there() {
        let (from, to) = neighbors();
        let world = World::new(SCREEN, &[from, to]);
        let pet = hesitating(&world, from, to);
        assert_eq!(pet.state.animation(), ("hesitate", false));
        assert!(pet.state.animated_at_refresh_rate());
        let run = |world: &World, mut pet: Critter| {
            for _ in 0..47 {
                pet = step(world, pet, FRAME, Input::Free);
                assert!(
                    matches!(pet.state, State::Hesitate { .. }),
                    "{:?}",
                    pet.state
                );
            }
            step(world, pet, FRAME * 2.0, Input::Free)
        };
        let jumping = run(&world, pet);
        let State::Jump { velocity, .. } = jumping.state else {
            panic!("no take-off: {:?}", jumping.state);
        };
        let State::Hesitate { leap, .. } = pet.state else {
            unreachable!()
        };
        assert_eq!(
            jump_velocity(&world, pet.feet, leap.to, JUMP_RISE),
            Some(velocity)
        );
        let mut flying = jumping;
        for _ in 0..240 {
            flying = step(&world, flying, FRAME, Input::Free);
            if flying.support().is_some() {
                break;
            }
        }
        assert_eq!(flying.support(), Some(top_of(to)));

        // The pet's own window may carry it; the jump starts from where it now stands.
        let carried = World::new(SCREEN, &[sill(1, 310.0, 520.0, 260.0), to]);
        let from_moved = run(&carried, pet);
        let State::Jump {
            velocity: launch, ..
        } = from_moved.state
        else {
            panic!("no take-off: {:?}", from_moved.state);
        };
        assert_ne!(launch, velocity);

        let target_moved = World::new(SCREEN, &[from, sill(2, 660.0, 470.0, 300.0)]);
        let cover = Window {
            id: 3,
            rect: Rect::from_origin_size(Point::new(600.0, 400.0), Point::new(360.0, 120.0)),
        };
        let covered = World::new(SCREEN, &[cover, from, to]);
        let target_gone = World::new(SCREEN, &[from]);
        for world in [&target_moved, &covered, &target_gone] {
            let cancelled = run(world, pet);
            assert!(
                matches!(cancelled.state, State::Idle(_)),
                "{:?}",
                cancelled.state
            );
            assert_eq!(cancelled.support(), Some(top_of(from)));
        }
        let fallen = step(&World::new(SCREEN, &[to]), pet, FRAME, Input::Free);
        assert!(matches!(fallen.state, State::Fall(_)));
        let pressed = step(&world, pet, FRAME, Input::Pressed);
        assert!(matches!(pressed.state, State::Idle(_)));
        assert!(matches!(
            step(&world, pressed, 1.0, Input::Free).state,
            State::Idle(_)
        ));
        let stay = step_with_activity(&world, pet, FRAME, Input::Free, Activity::Stay, pet.feet);
        assert!(matches!(stay.state, State::Sit(_)));
    }

    fn fishing_motion() -> PropMotion {
        // At the walking yaw (66 degrees) the line and boot hang 69 to 113 points ahead.
        PropMotion {
            seconds: 3.6,
            sweep: crate::prop::Sweep {
                min: [-50.0, -60.0, -40.0],
                max: [50.0, 150.0, 125.0],
            },
            dip: Some(crate::prop::Sweep {
                min: [-10.0, -60.0, 80.0],
                max: [10.0, -2.0, 120.0],
            }),
        }
    }

    fn ready_to_fish(world: &World, window: Window, x: f64, facing: f32) -> Critter {
        let mut pet = settled_on(world, window, x);
        pet.body.props[PropKind::Fishing as usize] = Some(fishing_motion());
        pet.facing = facing;
        pet.prop_wait = 0.01;
        pet
    }

    #[test]
    fn fishing_casts_past_a_real_corner_of_its_window() {
        let window = sill(4, 400.0, 420.0, 400.0);
        let world = World::new(SCREEN, &[window]);
        for (x, facing, expected) in [
            (780.0, 1.0, Some(1.0)),
            (780.0, -1.0, Some(1.0)),
            (800.0, 1.0, Some(1.0)),
            (420.0, 1.0, Some(-1.0)),
            (600.0, 1.0, None),
            (700.0, 1.0, None),
        ] {
            let pet = ready_to_fish(&world, window, x, facing);
            let next = step(&world, pet, FRAME, Input::Free);
            assert_eq!(
                next.prop_phase().map(|_| next.facing),
                expected,
                "x={x} facing={facing}"
            );
            if expected.is_some() {
                assert_eq!(next.feet, pet.feet);
                assert_eq!(next.state.animation(), ("fishing", false));
                assert_eq!(next.yaw(1.1519), next.facing * 1.1519);
            }
        }
        let fisher = ready_to_fish(&world, window, 780.0, 1.0);
        let mut no_dip = fisher;
        no_dip.body.props[PropKind::Fishing as usize] = Some(PropMotion {
            dip: None,
            ..fishing_motion()
        });
        let mut just_stopped = fisher;
        just_stopped.rest_age = 0.1;
        let mut walking = fisher;
        walking.state = State::Walk {
            target: 600.0,
            wall: None,
        };
        let mut grounded = fisher;
        grounded.relocate(&world, Point::new(780.0, SCREEN.bottom), true);
        grounded.rest_age = 1.0;
        grounded.prop_wait = 0.01;
        for pet in [no_dip, just_stopped, walking, grounded] {
            assert!(step(&world, pet, FRAME, Input::Free).prop_phase().is_none());
        }
        let blocked = |windows: &[Window]| {
            let world = World::new(SCREEN, windows);
            step(&world, fisher, FRAME, Input::Free)
                .prop_phase()
                .is_none()
        };
        // A front window over the corner, the line, or the side right below the top.
        let front = |left, top, width, height| Window {
            id: 9,
            rect: Rect::from_origin_size(Point::new(left, top), Point::new(width, height)),
        };
        assert!(blocked(&[front(760.0, 380.0, 200.0, 60.0), window]));
        assert!(blocked(&[front(820.0, 440.0, 120.0, 100.0), window]));
        assert!(blocked(&[front(790.0, 421.0, 120.0, 30.0), window]));
        // A window behind the line is only scenery.
        assert!(!blocked(&[window, front(820.0, 440.0, 120.0, 100.0)]));
        // The side has to be inside the usable area: near the screen edge it doesn't count.
        let at_edge = sill(4, 1040.0, 420.0, 400.0);
        let pet = ready_to_fish(&World::new(SCREEN, &[at_edge]), at_edge, 1370.0, 1.0);
        assert!(
            step(&World::new(SCREEN, &[at_edge]), pet, FRAME, Input::Free)
                .prop_phase()
                .is_none()
        );
        // The existing transparent window must hold the whole cast.
        let mut cramped = World::new(SCREEN, &[window]);
        cramped.prop_view = Some((
            Rect::from_origin_size(
                Point::new(780.0 - 160.0, 420.0 - 230.0),
                Point::new(220.0, 320.0),
            ),
            1.1519,
        ));
        assert!(
            step(&cramped, fisher, FRAME, Input::Free)
                .prop_phase()
                .is_none()
        );
    }

    #[test]
    fn fishing_follows_its_window_and_stops_when_the_corner_is_lost() {
        let window = sill(4, 400.0, 420.0, 400.0);
        let world = World::new(SCREEN, &[window]);
        let fishing = step(
            &world,
            ready_to_fish(&world, window, 780.0, 1.0),
            FRAME,
            Input::Free,
        );
        assert_eq!(
            fishing.prop_phase().map(|phase| phase.kind),
            Some(PropKind::Fishing)
        );
        let moved = World::new(SCREEN, &[sill(4, 380.0, 430.0, 400.0)]);
        let next = step(&moved, fishing, FRAME, Input::Free);
        assert_eq!(next.feet, fishing.feet + Point::new(-20.0, 10.0));
        assert!(next.prop_phase().is_some());
        let front = Window {
            id: 9,
            rect: Rect::from_origin_size(Point::new(800.0, 460.0), Point::new(100.0, 60.0)),
        };
        let covered = step(
            &World::new(SCREEN, &[front, sill(4, 380.0, 430.0, 400.0)]),
            next,
            FRAME,
            Input::Free,
        );
        assert!(matches!(covered.state, State::Idle(_)));
        assert_eq!(covered.feet, next.feet);
        let gone = step(&World::new(SCREEN, &[]), next, FRAME, Input::Free);
        assert!(matches!(gone.state, State::Fall(_)) && gone.prop_phase().is_none());
        let done = step(&moved, fishing, 3.6, Input::Free);
        assert!(matches!(done.state, State::Idle(5.0)));
    }

    #[test]
    fn cups_wait_for_a_seated_rest_on_the_ground_and_resume_it() {
        let window = sill(4, 400.0, 420.0, 400.0);
        let world = World::new(SCREEN, &[window]);
        let mut pet = naiwa(&world);
        pet.body.props[PropKind::Cups as usize] = test_motion(3.3);
        pet.state = State::Sit(9.5);
        pet.prop_wait = 0.01;
        assert!(step(&world, pet, FRAME, Input::Free).prop_phase().is_none());
        pet.rest_age = pet.body.sit_seconds;
        let active = step(&world, pet, FRAME, Input::Free);
        assert_eq!(
            active.prop_phase().map(|phase| phase.kind),
            Some(PropKind::Cups)
        );
        assert_eq!(active.feet, pet.feet);
        let done = step(&world, active, 3.3, Input::Free);
        assert!(matches!(done.state, State::Seated(9.5)));
        let pressed = step(&world, active, FRAME, Input::Pressed);
        assert!(matches!(pressed.state, State::Seated(_)) && pressed.prop_phase().is_none());
        let mut perched = settled_on(&world, window, 600.0);
        perched.body.props[PropKind::Cups as usize] = test_motion(3.3);
        perched.state = State::Seated(6.0);
        perched.prop_wait = 0.01;
        assert!(
            step(&world, perched, FRAME, Input::Free)
                .prop_phase()
                .is_none()
        );
    }

    #[test]
    fn new_props_share_the_existing_timer_one_at_a_time() {
        let world = World::new(SCREEN, &[]);
        let mut pet = naiwa(&world);
        pet.body.props[PropKind::Fan as usize] = test_motion(2.8);
        pet.body.props[PropKind::Cups as usize] = test_motion(3.3);
        pet.state = State::Seated(9.0);
        let before = pet.prop_wait;
        let quiet = step(&world, pet, before - 1.0, Input::Free);
        assert!(quiet.prop_phase().is_none());
        let mut seen = [false; PropKind::COUNT];
        for seed in 0..16 {
            let mut due = pet;
            due.prop_wait = FRAME;
            due.deck = Deck::new(seed);
            let active = step(&world, due, FRAME, Input::Free);
            let kind = active.prop_phase().unwrap().kind;
            seen[kind as usize] = true;
            assert!((240.0..=480.0).contains(&active.prop_wait));
            assert!(
                step(&world, active, 1.0, Input::Free)
                    .prop_phase()
                    .is_some_and(|phase| phase.kind == kind)
            );
        }
        assert!(seen[PropKind::Fan as usize] && seen[PropKind::Cups as usize]);
    }

    // M19: pacing and the show rotation.

    #[test]
    fn lying_is_rare_and_waits_ten_minutes_after_the_last_rest_on_the_back() {
        let world = World::new(SCREEN, &[]);
        let ground = world.at(GROUND, naiwa(&world).feet).unwrap();
        let mut lies = 0;
        let choices = 20_000;
        for seed in 0..choices {
            let mut pet = naiwa(&world);
            pet.random = seed;
            choose_activity(&world, &mut pet, ground);
            lies += usize::from(matches!(pet.state, State::Lie(_)));
        }
        let share = lies as f64 / choices as f64;
        assert!((0.025..0.035).contains(&share), "{share}");

        let seed = (0..100)
            .find(|&seed| {
                let mut candidate = naiwa(&world);
                candidate.random = seed;
                candidate.unit_random() >= LIE_ROLL
            })
            .unwrap();
        let mut lying = naiwa(&world);
        lying.random = seed;
        choose_activity(&world, &mut lying, ground);
        assert_eq!(lying.state.name(), "lie");
        let mut up = lying;
        while matches!(up.state, State::Lie(_) | State::Rise(_)) {
            up = step(&world, up, FRAME, Input::Free);
            assert!(up.since_lie <= FRAME * 1.01);
        }
        // The same roll sits until ten minutes have passed since getting up.
        for (since, expected) in [
            (up.since_lie, "sit"),
            (LIE_GAP - 0.1, "sit"),
            (LIE_GAP, "lie"),
        ] {
            let mut pet = up;
            pet.since_lie = since;
            pet.random = seed;
            choose_activity(&world, &mut pet, ground);
            assert_eq!(pet.state.name(), expected, "{since}");
        }
        // Those ten minutes count while it goes about its day, without lying again.
        let mut later = up;
        let mut steps = 0;
        while later.since_lie < LIE_GAP {
            later = step(&world, later, 0.1, Input::Free);
            assert!(!matches!(later.state, State::Lie(_)));
            steps += 1;
            assert!(steps <= 6_010);
        }
    }

    #[test]
    fn an_interrupted_show_counts_as_played_and_is_not_replayed() {
        let world = World::new(SCREEN, &[]);
        let mut pet = finish_ground_walk(&world, cola_pet(&world));
        pet.body.props[PropKind::Umbrella as usize] = test_motion(3.6);
        pet.rest_age = 0.7;
        pet.prop_wait = FRAME;
        let active = step(&world, pet, FRAME, Input::Free);
        let first = active.prop_phase().unwrap().kind;
        let pressed = step(&world, active, FRAME, Input::Pressed);
        assert!(pressed.prop_phase().is_none());
        assert_eq!(pressed.deck().last(), Some(&Show::Prop(first)));
        assert!(pressed.prop_wait > 200.0);
        let mut next = pet;
        next.deck = pressed.deck;
        let again = step(&world, next, FRAME, Input::Free);
        assert_ne!(again.prop_phase().unwrap().kind, first);
    }

    fn show_of(state: State) -> Option<Show> {
        match state {
            State::Prop { phase, .. } => Some(Show::Prop(phase.kind)),
            State::Rain { .. } => Some(Show::Rain),
            State::Door(_) => Some(Show::Door),
            _ => None,
        }
    }

    /// The other shows that would have started instead of `show` from `pet`, a step on.
    fn alternatives(world: &World, pet: Critter, dt: f64, show: Show) -> Vec<&'static str> {
        let mut probe = pet;
        if matches!(probe.state, State::Idle(_) | State::Sit(_)) {
            probe.rest_age += dt;
        }
        probe.support_still += dt;
        let (Some(id), Some(rest)) = (probe.support(), PropRest::from_state(probe.state)) else {
            return Vec::new();
        };
        let Some(surface) = world.at(id, probe.feet) else {
            return Vec::new();
        };
        probe
            .deck()
            .iter()
            .filter(|&&other| other != show)
            .filter(|&&other| probe.show_start(world, surface, other, rest).is_some())
            .map(|other| other.name())
            .collect()
    }

    /// Census limits among three windows, for each show: the fewest per hour (M18 had the
    /// door and the handkerchief at about 0.2) and the longest stretch without it.
    const SHOW_RATE_FLOOR: f64 = 0.4;
    const SHOW_LONGEST_WAIT: f64 = 6.0 * 3_600.0;

    fn census_seeds() -> Vec<u64> {
        let count = std::env::var("CENSUS_SEEDS")
            .ok()
            .and_then(|count| count.parse().ok())
            .unwrap_or(2);
        (1..=count).collect()
    }

    /// M19's frequency census with the bundled pet at the small size and no one at the
    /// mouse, on an empty desktop and among three still windows. Run it by hand:
    ///
    ///     cargo test --release show_census -- --ignored --nocapture
    ///
    /// CENSUS_HOURS sets the hours per seed (default 6); seeds 1 and 2 run on each desktop.
    #[test]
    #[ignore = "simulates a day of activity; run by hand"]
    fn show_census() {
        let screen = Rect {
            left: 0.0,
            top: 0.0,
            right: 1_920.0,
            bottom: 1_040.0,
        };
        let windows = [
            (1, 1_180.0, 140.0, 560.0, 420.0),
            (2, 160.0, 260.0, 900.0, 640.0),
            (3, 980.0, 520.0, 760.0, 460.0),
        ]
        .map(|(id, left, top, width, height)| Window {
            id,
            rect: Rect::from_origin_size(Point::new(left, top), Point::new(width, height)),
        });
        let pet = crate::model::Asset::load(None).unwrap().pet;
        let hours: f64 = std::env::var("CENSUS_HOURS")
            .ok()
            .and_then(|hours| hours.parse().ok())
            .unwrap_or(6.0);
        let dt = 1.0 / 30.0;
        for (desktop, windows) in [
            ("ground only", &windows[..0]),
            ("three windows", &windows[..]),
        ] {
            let world = World::with_size(screen, windows, 0.75, pet.height_points);
            let mut time_in = BTreeMap::<&str, f64>::new();
            let mut entries = BTreeMap::<&str, u32>::new();
            let mut shows = BTreeMap::<&str, u32>::new();
            let mut fits = BTreeMap::<&str, f64>::new();
            let (mut lies, mut lie_gap, mut dropped, mut repeats) = (0, f64::INFINITY, 0, 0);
            let mut longest = [0.0_f64; Show::COUNT];
            let mut fidgets = [0_u32; MAX_FIDGETS];
            let mut total = 0.0;
            for seed in census_seeds() {
                let mut critter = Critter::new(&world, seed);
                critter.body = pet.body;
                critter.relocate(&world, critter.feet, true);
                let mut elapsed = 0.0;
                let mut last_show = None;
                let mut lie_end = None::<f64>;
                let mut since = [0.0_f64; Show::COUNT];
                while elapsed < hours * 3_600.0 {
                    let previous = critter;
                    critter = step(&world, critter, dt, Input::Free);
                    elapsed += dt;
                    for (since, longest) in since.iter_mut().zip(&mut longest) {
                        *since += dt;
                        *longest = longest.max(*since);
                    }
                    let name = critter.state.name();
                    *time_in.entry(name).or_default() += dt;
                    if name != previous.state.name() {
                        *entries.entry(name).or_default() += 1;
                    }
                    let lying = |state: State| matches!(state, State::Lie(_) | State::Rise(_));
                    if lying(critter.state) && !lying(previous.state) {
                        lies += 1;
                        if let Some(end) = lie_end {
                            lie_gap = f64::min(lie_gap, elapsed - end);
                        }
                    } else if lying(previous.state) && !lying(critter.state) {
                        lie_end = Some(elapsed);
                    }
                    if let Some(fidget) = critter.fidget()
                        && previous.fidget().is_none()
                    {
                        fidgets[fidget.index] += 1;
                    }
                    if previous.show_window > 0.0
                        && critter.show_window == 0.0
                        && show_of(critter.state).is_none()
                    {
                        dropped += 1;
                    }
                    if std::env::var("CENSUS_FITS").is_ok()
                        && (elapsed / 0.5).floor() != ((elapsed - dt) / 0.5).floor()
                        && let (Some(id), Some(rest)) =
                            (critter.support(), PropRest::from_state(critter.state))
                        && let Some(surface) = world.at(id, critter.feet)
                    {
                        for show in Show::ALL {
                            if critter.show_start(&world, surface, show, rest).is_some() {
                                *fits.entry(show.name()).or_default() += 0.5;
                            }
                        }
                    }
                    if let Some(show) = show_of(critter.state)
                        && show_of(previous.state).is_none()
                    {
                        *shows.entry(show.name()).or_default() += 1;
                        since[show.index()] = 0.0;
                        if last_show == Some(show) {
                            let others = alternatives(&world, previous, dt, show);
                            println!(
                                "{desktop} seed {seed}: {} again at {elapsed:.0}s, others {others:?}",
                                show.name()
                            );
                            assert!(others.is_empty());
                            repeats += 1;
                        }
                        last_show = Some(show);
                    }
                }
                total += elapsed;
            }
            let per_hour = |count: u32| f64::from(count) * 3_600.0 / total;
            let played: u32 = shows.values().sum();
            println!("== {desktop}: {:.1} h", total / 3_600.0);
            let mut states: Vec<_> = time_in.iter().collect();
            states.sort_by(|a, b| b.1.total_cmp(a.1));
            for (name, seconds) in states {
                let count = entries.get(name).copied().unwrap_or(0);
                println!(
                    "{name:14} {:6.1}/h {:5.1}% mean {:5.1}s",
                    per_hour(count),
                    100.0 * seconds / total,
                    seconds / f64::from(count.max(1))
                );
            }
            for show in Show::ALL {
                println!(
                    "show {:12} {:5.2}/h, longest wait {:4.1} h",
                    show.name(),
                    per_hour(shows.get(show.name()).copied().unwrap_or(0)),
                    longest[show.index()] / 3_600.0
                );
            }
            let fidget_count: u32 = fidgets.iter().sum();
            println!(
                "fidgets {:.1}/h (one every {:.1}s), by clip {:?}",
                per_hour(fidget_count),
                total / f64::from(fidget_count.max(1)),
                fidgets
                    .iter()
                    .map(|&count| (per_hour(count) * 10.0).round() / 10.0)
                    .collect::<Vec<_>>()
            );
            println!(
                "shows {:.2}/h, dropped rounds {:.2}/h, repeats {repeats}; lies {:.2}/h, shortest gap {:.1} min",
                per_hour(played),
                per_hour(dropped),
                per_hour(lies),
                lie_gap / 60.0
            );
            for (name, seconds) in &fits {
                println!(
                    "fits {name:12} {:5.2}% of the time",
                    100.0 * seconds / total
                );
            }
            assert!(per_hour(lies) <= 10.0 && lie_gap >= LIE_GAP);
            assert!(
                (8.0..=12.0).contains(&per_hour(played)),
                "{}",
                per_hour(played)
            );
            if !windows.is_empty() {
                for show in Show::ALL {
                    let rate = per_hour(shows.get(show.name()).copied().unwrap_or(0));
                    assert!(rate >= SHOW_RATE_FLOOR, "{} {rate}", show.name());
                    assert!(
                        longest[show.index()] <= SHOW_LONGEST_WAIT,
                        "{} {}",
                        show.name(),
                        longest[show.index()]
                    );
                }
            }
        }
    }

    // M20: idle fidgets.

    const FIDGETS: [Option<f64>; MAX_FIDGETS] = [
        Some(1.6),
        Some(2.0),
        Some(1.2),
        None,
        None,
        None,
        None,
        None,
    ];

    fn fidgety(world: &World) -> Critter {
        let mut pet = naiwa(world);
        pet.body.fidgets = FIDGETS;
        pet.settle(5.0);
        pet.fidget_wait = FRAME;
        pet
    }

    #[test]
    fn a_fidget_plays_only_over_a_settled_idle_that_outlasts_it() {
        let window = sill(6, 500.0, 420.0, 400.0);
        let world = World::new(SCREEN, &[window]);
        let pet = fidgety(&world);
        let playing = step(&world, pet, FRAME, Input::Free);
        let fidget = playing.fidget().unwrap();
        assert_eq!(fidget.elapsed, 0.0);
        assert!(matches!(playing.state, State::Idle(left) if (left - (5.0 - FRAME)).abs() < 1e-9));
        assert!((50.0..=90.0).contains(&playing.fidget_wait));
        assert_eq!((playing.random, playing.feet), (pet.random, pet.feet));
        assert_eq!(playing.state.animation(), ("idle", true));
        assert!(!playing.state.animated_at_refresh_rate());

        // It plays to its end over the same idle, which keeps counting down.
        let mut pet_on = playing;
        let mut frames = 0;
        while pet_on.fidget().is_some() {
            pet_on = step(&world, pet_on, FRAME, Input::Free);
            frames += 1;
        }
        let length = FIDGETS[fidget.index].unwrap();
        assert!(
            (f64::from(frames) * FRAME - length).abs() <= 1.5 * FRAME,
            "{frames}"
        );
        assert!(matches!(pet_on.state, State::Idle(left) if left > 5.0 - length - 0.1));

        let mut unsettled = pet;
        unsettled.rest_age = 0.1;
        let mut short = pet;
        short.state = State::Idle(1.0);
        let mut seated = pet;
        seated.state = State::Sit(5.0);
        let mut thinking = pet;
        thinking.state = State::Think(5.0);
        let mut perched_on_moving = settled_on(&world, window, 700.0);
        perched_on_moving.body.fidgets = FIDGETS;
        perched_on_moving.fidget_wait = FRAME;
        for blocked in [unsettled, short, seated, thinking] {
            assert!(step(&world, blocked, FRAME, Input::Free).fidget().is_none());
        }
        // Only the shortest fits a little over a second of idle.
        let mut brief = pet;
        brief.state = State::Idle(1.3);
        assert_eq!(
            step(&world, brief, FRAME, Input::Free)
                .fidget()
                .map(|f| f.index),
            Some(2)
        );
        // A settled window top is fine, unless the window is moving under it.
        assert!(
            step(&world, perched_on_moving, FRAME, Input::Free)
                .fidget()
                .is_some()
        );
        let moved = World::new(SCREEN, &[sill(6, 505.0, 420.0, 400.0)]);
        assert!(
            step(&moved, perched_on_moving, FRAME, Input::Free)
                .fidget()
                .is_none()
        );
        // Other modes neither play one nor count toward the next.
        let stay = step_with_activity(&world, pet, 5.0, Input::Free, Activity::Stay, pet.feet);
        assert!(stay.fidget().is_none());
        assert_eq!(stay.fidget_wait, pet.fidget_wait);
        let mut plain = pet;
        plain.body.fidgets = [None; MAX_FIDGETS];
        let plain = step(&world, plain, FRAME, Input::Free);
        assert!(plain.fidget().is_none());
        assert_eq!(plain.fidget_wait, pet.fidget_wait);
    }

    #[test]
    fn a_fidget_stops_for_good_at_gestures_moves_and_mode_changes() {
        let window = sill(6, 500.0, 420.0, 400.0);
        let world = World::new(SCREEN, &[window]);
        let mut pet = settled_on(&world, window, 700.0);
        pet.body.fidgets = FIDGETS;
        pet.body.poke_seconds = Some(0.5);
        pet.fidget_wait = FRAME;
        let playing = step(
            &world,
            step(&world, pet, FRAME, Input::Free),
            FRAME,
            Input::Free,
        );
        assert!(playing.fidget().is_some_and(|fidget| fidget.elapsed > 0.0));
        let moved = World::new(SCREEN, &[sill(6, 505.0, 420.0, 400.0)]);
        let mut paused = playing;
        paused.cancel_prop();
        let stopped = [
            step(&world, playing, FRAME, Input::Pressed),
            step(&world, playing, FRAME, Input::Poke(playing.feet.x)),
            step(&world, playing, FRAME, Input::Hold(playing.feet)),
            step(&moved, playing, FRAME, Input::Free),
            step_with_activity(
                &world,
                playing,
                FRAME,
                Input::Free,
                Activity::Stay,
                playing.feet,
            ),
            paused,
        ];
        for mut pet in stopped {
            assert!(pet.fidget().is_none());
            // Nothing resumes it: the next one is a whole interval away.
            for _ in 0..90 {
                pet = step(&world, pet, FRAME, Input::Free);
                assert!(pet.fidget().is_none());
            }
        }
    }

    #[test]
    fn a_due_show_waits_for_a_fidget_to_finish() {
        let world = World::new(SCREEN, &[]);
        let mut pet = fidgety(&world);
        pet.body.props[PropKind::Umbrella as usize] = test_motion(3.6);
        let mut pet = step(&world, pet, FRAME, Input::Free);
        assert!(pet.fidget().is_some());
        pet.prop_wait = FRAME;
        let mut frames = 0;
        while pet.prop_phase().is_none() {
            pet = step(&world, pet, FRAME, Input::Free);
            frames += 1;
            assert!(frames < 200);
        }
        assert!(pet.fidget().is_none());
        assert!(f64::from(frames) * FRAME >= 1.1, "{frames}");
    }

    #[test]
    fn fidgets_come_about_every_minute_or_so_and_never_twice_running() {
        let world = World::new(SCREEN, &[sill(6, 500.0, 420.0, 400.0)]);
        let mut pet = Critter::new(&world, 7);
        pet.body = Body {
            fidgets: FIDGETS,
            ..NAIWA
        };
        let mut starts = Vec::new();
        let mut elapsed = 0.0;
        while elapsed < 3.0 * 3_600.0 {
            let previous = pet;
            pet = step(&world, pet, 1.0 / 30.0, Input::Free);
            elapsed += 1.0 / 30.0;
            if let Some(fidget) = pet.fidget()
                && previous.fidget().is_none()
            {
                assert!(matches!(pet.state, State::Idle(_)));
                assert!(pet.support().is_some_and(|id| id.edge == Edge::Top));
                starts.push((elapsed, fidget.index));
            }
        }
        let mean = (starts.last().unwrap().0 - starts[0].0) / (starts.len() - 1) as f64;
        println!(
            "{} fidgets in three hours, one every {mean:.1}s",
            starts.len()
        );
        assert!((60.0..=90.0).contains(&mean), "{mean}");
        assert!(starts.windows(2).all(|pair| pair[0].1 != pair[1].1));
        for index in 0..3 {
            assert!(starts.iter().any(|&(_, played)| played == index));
        }
    }

    #[test]
    fn fidgets_leave_the_route_and_its_random_sequence_unchanged() {
        let world = World::new(SCREEN, &[sill(6, 500.0, 420.0, 400.0)]);
        let mut plain = Critter::new(&world, 11);
        plain.body = NAIWA;
        let mut fidgety = plain;
        fidgety.body.fidgets = FIDGETS;
        let mut played = 0;
        let mut targets = 0;
        for _ in 0..30 * 60 * 60 {
            let before = fidgety.fidget();
            plain = step(&world, plain, FRAME, Input::Free);
            fidgety = step(&world, fidgety, FRAME, Input::Free);
            played += usize::from(fidgety.fidget().is_some() && before.is_none());
            assert_eq!(fidgety.state.name(), plain.state.name());
            assert_eq!(fidgety.feet, plain.feet);
            assert_eq!(fidgety.support(), plain.support());
            assert_eq!(fidgety.random, plain.random);
            if let (State::Walk { target: a, .. }, State::Walk { target: b, .. }) =
                (fidgety.state, plain.state)
            {
                assert_eq!(a, b);
                targets += 1;
            }
        }
        assert!(played >= 15 && targets > 0, "{played} {targets}");
    }
}
