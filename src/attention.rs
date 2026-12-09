//! What the pet makes of the cursor: where its head turns, a cursor that rushes past,
//! strokes over its head, a shake while it is held, and how long the cursor has been
//! still. Everything works on the 30 Hz cursor readings the platforms already take, in
//! desktop points, with lengths given in body heights.
use crate::motion::Point;

/// The widest head turn toward the cursor, in radians: sideways and up or down.
pub const LOOK_YAW: f32 = 50.0 * std::f32::consts::PI / 180.0;
pub const LOOK_PITCH: f32 = 25.0 * std::f32::consts::PI / 180.0;
/// How far from the feet the cursor is watched, in body heights.
pub const LOOK_RANGE: f64 = 2.0;
/// Seconds a cursor that stopped is still watched.
pub const LOOK_LINGER: f64 = 3.0;
/// The gaze aims through a point this far in front of the head, in body heights, so a
/// cursor right above or below the head turns it toward the viewer.
const LOOK_DEPTH: f64 = 0.8;
/// Seconds to turn fully toward the cursor, to turn back, and the smoothing time constant.
const LOOK_IN: f32 = 0.3;
const LOOK_OUT: f32 = 0.6;
const LOOK_EASE: f32 = 0.12;
/// A cursor this fast, in body heights a second, whose path comes within `RUSH_REACH`
/// body heights of the body's middle, has rushed past.
const RUSH_SPEED: f64 = 9.0;
const RUSH_REACH: f64 = 1.1;
/// The least travel, in body heights, before a change of direction counts as a stroke over
/// the head; the turns a rub needs, and the seconds they must fall within.
const STROKE: f64 = 0.06;
const STROKES: usize = 3;
const STROKE_WINDOW: f64 = 1.2;
/// Turns closer together than this keep one rub going, in seconds.
const STROKE_GAP: f64 = 0.7;
/// Seconds the cursor may leave the head without breaking a rub.
const STROKE_SLIP: f64 = 0.25;
/// Seconds of steady rubbing that turn a nuzzle into a ticklish roll.
pub const TICKLE_AFTER: f64 = 4.0;
/// The least swing, in body heights, and how many turns within how many seconds make a
/// held pet dizzy.
const SWING: f64 = 0.6;
const SWINGS: usize = 4;
const SWING_WINDOW: f64 = 1.5;
/// Seconds of a still cursor before a pet in free activity falls asleep, by day and late
/// at night.
pub const AWAY: f64 = 300.0;
pub const NIGHT_AWAY: f64 = 120.0;
/// The least time between two startles, in seconds.
pub const STARTLE_REST: f64 = 6.0;

/// How far a pet rendered at `render_yaw` turns its head toward `target`: yaw about its
/// up axis (positive turns toward screen right) and pitch (positive looks down), both
/// within the gaze limits.
pub fn look_angles(head: Point, target: Point, render_yaw: f32, height: f64) -> (f32, f32) {
    let height = height.max(1.0);
    let dx = (target.x - head.x) / height;
    let dy = (target.y - head.y) / height;
    let across = dx.atan2(LOOK_DEPTH) as f32;
    let yaw = (across - render_yaw).clamp(-LOOK_YAW, LOOK_YAW);
    let pitch = (dy.atan2(dx.hypot(LOOK_DEPTH)) as f32).clamp(-LOOK_PITCH, LOOK_PITCH);
    (yaw, pitch)
}

/// The head turn on screen: angles that ease toward a target and a weight that fades the
/// whole turn in and out.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Gaze {
    yaw: f32,
    pitch: f32,
    weight: f32,
}

impl Gaze {
    /// Follows `target` angles, or turns back to rest without one.
    pub fn step(&mut self, target: Option<(f32, f32)>, seconds: f64) {
        let dt = seconds.clamp(0.0, 0.1) as f32;
        if let Some((yaw, pitch)) = target {
            if self.weight <= 0.0 {
                // Fade in toward where the cursor is, not from where it last was.
                (self.yaw, self.pitch) = (yaw, pitch);
            }
            let k = 1.0 - (-dt / LOOK_EASE).exp();
            self.yaw += (yaw - self.yaw) * k;
            self.pitch += (pitch - self.pitch) * k;
            self.weight = (self.weight + dt / LOOK_IN).min(1.0);
        } else {
            self.weight = (self.weight - dt / LOOK_OUT).max(0.0);
        }
    }

    /// The turn to apply now, eased by the weight.
    pub fn turn(&self) -> (f32, f32) {
        let w = self.weight * self.weight * (3.0 - 2.0 * self.weight);
        (self.yaw * w, self.pitch * w)
    }

    pub fn active(&self) -> bool {
        self.weight > 0.0
    }
}

fn distance_to_segment(point: Point, from: Point, to: Point) -> f64 {
    let segment = to - from;
    let length = segment.x * segment.x + segment.y * segment.y;
    let t = if length > 0.0 {
        (((point.x - from.x) * segment.x + (point.y - from.y) * segment.y) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let nearest = Point::new(from.x + segment.x * t, from.y + segment.y * t);
    (point.x - nearest.x).hypot(point.y - nearest.y)
}

/// Whether the cursor rushed past between two readings `seconds` apart: fast, and on a
/// path that came close to `middle`, the middle of the body.
pub fn rushed_past(from: Point, to: Point, seconds: f64, middle: Point, height: f64) -> bool {
    let travel = to - from;
    seconds > 0.0
        && travel.x.hypot(travel.y) >= RUSH_SPEED * height * seconds
        && distance_to_segment(middle, from, to) <= RUSH_REACH * height
}

/// Changes of direction along one axis: each counts once the position has gone back at
/// least `travel` from the farthest point of the previous run.
#[derive(Clone, Copy, Debug, Default)]
struct Turns {
    extreme: Option<f64>,
    direction: f64,
    /// When the current run in one direction began.
    run_start: f64,
    /// Times of the latest turns, newest last.
    times: [f64; 4],
    count: usize,
    /// When the first run leading to the current turns began.
    since: f64,
}

impl Turns {
    /// Feeds one reading; returns whether it was a turn.
    fn feed(&mut self, time: f64, position: f64, travel: f64, gap: f64) -> bool {
        if self.count > 0 && time - self.times[3] > gap {
            // The turns stopped: start over from here.
            *self = Self {
                extreme: Some(position),
                ..Self::default()
            };
            return false;
        }
        let Some(extreme) = self.extreme else {
            self.extreme = Some(position);
            return false;
        };
        let moved = position - extreme;
        if self.direction == 0.0 {
            if moved.abs() >= travel {
                self.direction = moved.signum();
                self.extreme = Some(position);
                self.run_start = time;
            }
            return false;
        }
        if moved.signum() == self.direction {
            self.extreme = Some(position);
            return false;
        }
        if moved.abs() < travel {
            return false;
        }
        if self.count == 0 {
            self.since = self.run_start;
        }
        self.direction = -self.direction;
        self.extreme = Some(position);
        self.run_start = time;
        self.times.rotate_left(1);
        self.times[3] = time;
        self.count += 1;
        true
    }

    /// Whether the last `n` turns fell within `window` seconds.
    fn within(&self, n: usize, window: f64) -> bool {
        (1..=self.times.len()).contains(&n)
            && self.count >= n
            && self.times[3] - self.times[4 - n] <= window
    }

    /// Seconds since the run of turns began, while it lasts.
    fn running(&self, time: f64, gap: f64) -> f64 {
        if self.count > 0 && time - self.times[3] <= gap {
            time - self.since
        } else {
            0.0
        }
    }
}

/// Strokes back and forth over the head.
#[derive(Clone, Copy, Debug, Default)]
pub struct Strokes {
    turns: Turns,
    seen: Option<f64>,
}

/// What a reading over the head adds up to.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rubbing {
    /// This reading completed enough turns, close enough together, for a rub.
    pub rubbed: bool,
    /// Seconds the strokes have kept coming, or zero.
    pub seconds: f64,
}

impl Strokes {
    /// Feeds the cursor's x while it is over the head with no button down, or `None`.
    pub fn feed(&mut self, time: f64, x: Option<f64>, height: f64) -> Rubbing {
        let Some(x) = x else {
            if self.seen.is_some_and(|seen| time - seen > STROKE_SLIP) {
                *self = Self::default();
            }
            return Rubbing {
                rubbed: false,
                seconds: self.turns.running(time, STROKE_GAP),
            };
        };
        self.seen = Some(time);
        let turned = self.turns.feed(time, x, STROKE * height, STROKE_GAP);
        Rubbing {
            rubbed: turned && self.turns.within(STROKES, STROKE_WINDOW),
            seconds: self.turns.running(time, STROKE_GAP),
        }
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// Big swings of a held pet, along either axis.
#[derive(Clone, Copy, Debug, Default)]
pub struct Swings {
    across: Turns,
    up: Turns,
    shaken: bool,
}

impl Swings {
    /// Feeds the cursor while the pet is held; returns whether it has been shaken enough.
    pub fn feed(&mut self, time: f64, cursor: Point, height: f64) -> bool {
        let travel = SWING * height;
        for (turns, position) in [(&mut self.across, cursor.x), (&mut self.up, cursor.y)] {
            if turns.feed(time, position, travel, SWING_WINDOW)
                && turns.within(SWINGS, SWING_WINDOW)
            {
                self.shaken = true;
            }
        }
        self.shaken
    }

    pub fn shaken(&self) -> bool {
        self.shaken
    }
}

/// The cursor readings so far: the latest one, and when the cursor last moved.
#[derive(Clone, Copy, Debug, Default)]
pub struct Cursor {
    last: Option<(f64, Point)>,
    moved_at: f64,
}

/// One reading compared with the one before.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reading {
    pub cursor: Point,
    pub moved: bool,
    /// The previous reading and the seconds since it, when there was one.
    pub previous: Option<(Point, f64)>,
}

impl Cursor {
    pub fn read(&mut self, time: f64, cursor: Point) -> Reading {
        let previous = self.last.map(|(at, point)| (point, time - at));
        let moved = previous.is_some_and(|(point, _)| {
            (point.x - cursor.x).abs() > 0.01 || (point.y - cursor.y).abs() > 0.01
        });
        if moved || previous.is_none() {
            self.moved_at = time;
        }
        self.last = Some((time, cursor));
        Reading {
            cursor,
            moved,
            previous,
        }
    }

    /// Seconds since the cursor last moved.
    pub fn still_for(&self, time: f64) -> f64 {
        if self.last.is_some() {
            time - self.moved_at
        } else {
            0.0
        }
    }

    pub fn last(&self) -> Option<Point> {
        self.last.map(|(_, point)| point)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const H: f64 = 140.0;

    #[test]
    fn the_gaze_turns_toward_the_cursor_within_its_limits() {
        let head = Point::new(500.0, 400.0);
        // Ahead and level, facing right: a small turn further right, no pitch.
        let (yaw, pitch) = look_angles(head, Point::new(500.0 + H, 400.0), 0.68, H);
        assert!(yaw > 0.0 && yaw < LOOK_YAW);
        assert!(pitch.abs() < 1e-6);
        // Far behind and far below: both turns stop at their limits.
        let (yaw, pitch) = look_angles(head, Point::new(500.0 - 3.0 * H, 400.0 + 3.0 * H), 0.68, H);
        assert_eq!(yaw, -LOOK_YAW);
        assert_eq!(pitch, LOOK_PITCH);
        let (_, pitch) = look_angles(head, Point::new(500.0, 400.0 - 5.0 * H), 0.0, H);
        assert_eq!(pitch, -LOOK_PITCH);
        // Right above the head, a pet facing the camera only looks up.
        let (yaw, pitch) = look_angles(head, Point::new(500.0, 400.0 - H), 0.0, H);
        assert!(yaw.abs() < 1e-6 && pitch < 0.0);
        // Mirrored when facing the other way.
        let right = look_angles(head, Point::new(560.0, 380.0), 0.68, H);
        let left = look_angles(head, Point::new(440.0, 380.0), -0.68, H);
        assert!((right.0 + left.0).abs() < 1e-6 && (right.1 - left.1).abs() < 1e-6);
    }

    #[test]
    fn the_gaze_eases_in_follows_smoothly_and_turns_back_to_rest() {
        let mut gaze = Gaze::default();
        assert!(!gaze.active());
        gaze.step(Some((0.5, 0.2)), 1.0 / 30.0);
        let (yaw, _) = gaze.turn();
        assert!(gaze.active() && yaw > 0.0 && yaw < 0.1);
        for _ in 0..30 {
            gaze.step(Some((0.5, 0.2)), 1.0 / 30.0);
        }
        let (yaw, pitch) = gaze.turn();
        assert!((yaw - 0.5).abs() < 1e-3 && (pitch - 0.2).abs() < 1e-3);
        // A jump in the target is followed over a few frames, never in one.
        gaze.step(Some((-0.5, 0.2)), 1.0 / 30.0);
        let (yaw, _) = gaze.turn();
        assert!(yaw > 0.0 && yaw < 0.5);
        // Without a target it turns back over about 0.6 seconds and stays at rest.
        let mut frames = 0;
        while gaze.active() {
            gaze.step(None, 1.0 / 30.0);
            frames += 1;
            assert!(frames <= 19);
        }
        assert!(frames >= 17);
        assert_eq!(gaze.turn(), (0.0, 0.0));
    }

    #[test]
    fn only_a_fast_cursor_whose_path_comes_close_rushes_past() {
        let middle = Point::new(500.0, 900.0);
        let dt = 1.0 / 30.0;
        // 1,500 points a second, straight across the body.
        let a = Point::new(470.0, 880.0);
        let b = Point::new(520.0, 880.0);
        assert!(rushed_past(a, b, dt, middle, H));
        // The same speed two body heights above it.
        let high = Point::new(0.0, -2.0 * H);
        assert!(!rushed_past(a + high, b + high, dt, middle, H));
        // Close but slow.
        assert!(!rushed_past(a, Point::new(480.0, 880.0), dt, middle, H));
        // A fast path that starts beside the body and leaves still counts.
        assert!(rushed_past(
            Point::new(560.0, 900.0),
            Point::new(610.0, 900.0),
            dt,
            middle,
            H
        ));
        assert!(!rushed_past(a, b, 0.0, middle, H));
    }

    /// Readings at 30 Hz along `xs`, over the head.
    fn rub(strokes: &mut Strokes, start: f64, xs: &[f64]) -> Vec<Rubbing> {
        xs.iter()
            .enumerate()
            .map(|(i, &x)| strokes.feed(start + i as f64 / 30.0, Some(x), H))
            .collect()
    }

    /// Back and forth `amplitude` points around 500, one stroke every `frames` readings.
    fn back_and_forth(amplitude: f64, frames: usize, count: usize) -> Vec<f64> {
        let mut xs = Vec::new();
        for stroke in 0..count {
            let (from, to) = if stroke % 2 == 0 {
                (-amplitude, amplitude)
            } else {
                (amplitude, -amplitude)
            };
            for i in 0..frames {
                xs.push(500.0 + from + (to - from) * i as f64 / frames as f64);
            }
        }
        xs
    }

    #[test]
    fn three_quick_turns_over_the_head_make_a_rub() {
        let mut strokes = Strokes::default();
        // Four strokes of 20 points, 0.2 seconds each: the third turn makes the rub.
        let readings = rub(&mut strokes, 0.0, &back_and_forth(20.0, 6, 4));
        let first = readings.iter().position(|r| r.rubbed).expect("a rub");
        assert!((18..=21).contains(&first), "{first}");
        assert_eq!(readings.iter().filter(|r| r.rubbed).count(), 1);
        assert!(readings[first].seconds > 0.0);
    }

    #[test]
    fn small_slow_or_interrupted_strokes_are_not_a_rub() {
        // Wiggles under the stroke length.
        let mut s = Strokes::default();
        assert!(
            rub(&mut s, 0.0, &back_and_forth(3.0, 6, 10))
                .iter()
                .all(|r| !r.rubbed)
        );
        // Turns spread over more than 1.2 seconds.
        let mut s = Strokes::default();
        assert!(
            rub(&mut s, 0.0, &back_and_forth(20.0, 20, 4))
                .iter()
                .all(|r| !r.rubbed)
        );
        // A button held (no reading over the head) for longer than a slip starts over.
        let mut s = Strokes::default();
        rub(&mut s, 0.0, &back_and_forth(20.0, 6, 2));
        for i in 0..10 {
            s.feed(0.4 + f64::from(i) / 30.0, None, H);
        }
        let after = rub(&mut s, 0.8, &back_and_forth(20.0, 6, 2));
        assert!(after.iter().all(|r| !r.rubbed));
        // A brief slip off the head keeps the rub going.
        let mut s = Strokes::default();
        rub(&mut s, 0.0, &back_and_forth(20.0, 6, 2));
        s.feed(0.4, None, H);
        s.feed(0.433, None, H);
        let after = rub(&mut s, 0.466, &back_and_forth(20.0, 6, 2));
        assert!(after.iter().any(|r| r.rubbed));
    }

    #[test]
    fn steady_rubbing_counts_up_until_the_strokes_stop() {
        let mut s = Strokes::default();
        let readings = rub(&mut s, 0.0, &back_and_forth(20.0, 6, 24));
        let last = readings.last().unwrap();
        assert!(last.seconds > TICKLE_AFTER, "{}", last.seconds);
        // Holding still over the head ends the run once the turns stop coming.
        let end = 24.0 * 6.0 / 30.0;
        let mut seconds = last.seconds;
        for i in 0..30 {
            seconds = s.feed(end + f64::from(i) / 30.0, Some(480.0), H).seconds;
        }
        assert_eq!(seconds, 0.0);
    }

    #[test]
    fn four_big_swings_in_a_second_and_a_half_shake_the_pet() {
        let mut swings = Swings::default();
        let mut time = 0.0;
        // Small shakes never count.
        for x in back_and_forth(20.0, 4, 12) {
            assert!(!swings.feed(time, Point::new(x, 300.0), H));
            time += 1.0 / 30.0;
        }
        // Big slow swings, one every 0.6 seconds, are too slow.
        let mut swings = Swings::default();
        for x in back_and_forth(60.0, 18, 6) {
            assert!(!swings.feed(time, Point::new(x, 300.0), H));
            time += 1.0 / 30.0;
        }
        // Big quick swings, one every 0.27 seconds; also up and down.
        for axis in [0, 1] {
            let mut swings = Swings::default();
            let mut shaken_at = None;
            for (i, v) in back_and_forth(60.0, 8, 6).into_iter().enumerate() {
                let cursor = if axis == 0 {
                    Point::new(v, 300.0)
                } else {
                    Point::new(300.0, v)
                };
                if swings.feed(time, cursor, H) && shaken_at.is_none() {
                    shaken_at = Some(i);
                }
                time += 1.0 / 30.0;
            }
            let i = shaken_at.expect("shaken");
            assert!((32..40).contains(&i), "{i}");
            assert!(swings.shaken());
        }
    }

    #[test]
    fn any_cursor_move_restarts_the_still_time() {
        let mut cursor = Cursor::default();
        assert_eq!(cursor.still_for(5.0), 0.0);
        let first = cursor.read(1.0, Point::new(10.0, 10.0));
        assert!(!first.moved && first.previous.is_none());
        let same = cursor.read(200.0, Point::new(10.0, 10.0));
        assert!(!same.moved);
        assert_eq!(same.previous, Some((Point::new(10.0, 10.0), 199.0)));
        assert_eq!(cursor.still_for(301.0), 300.0);
        let nudge = cursor.read(302.0, Point::new(10.5, 10.0));
        assert!(nudge.moved);
        assert_eq!(cursor.still_for(302.0), 0.0);
        assert_eq!(cursor.last(), Some(Point::new(10.5, 10.0)));
    }
}
