use std::f64::consts::PI;
use std::ops::{Add, Sub};

pub const WINDOW_SIZE: f64 = 320.0;
pub const PET_HEIGHT: f32 = 140.0;
// A held pose is not redrawn; this rate only steps behavior.
pub const HELD_RATE: u32 = 10;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    pub fn pixel_aligned(self, scale: f64) -> Self {
        Self::new(
            (self.x * scale).round() / scale,
            (self.y * scale).round() / scale,
        )
    }
}

impl Add for Point {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self::new(self.x + other.x, self.y + other.y)
    }
}

impl Sub for Point {
    type Output = Self;

    fn sub(self, other: Self) -> Self {
        Self::new(self.x - other.x, self.y - other.y)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Pet,
    Desktop,
    Walk(u16),
    Idle,
    Still,
    Demo,
    Scenes,
}

impl Mode {
    /// `moving` covers motion, dragging and cross-fades; `held` means the pose
    /// has stopped changing, as after a finished sit.
    pub fn frame_rate(self, refresh_hz: u32, moving: bool, held: bool) -> u32 {
        let limit = match (self, moving) {
            (Self::Walk(_) | Self::Demo | Self::Scenes, _) | (_, true) => 60,
            _ if held => HELD_RATE,
            _ => 30,
        };
        refresh_hz.min(limit).max(1)
    }
}

// A horizontal loop with semicircular turns keeps the speed constant at the ends.
pub struct Track {
    pub center: Point,
    pub straight: f64,
    pub radius: f64,
}

impl Track {
    pub fn position(&self, distance: f64) -> Point {
        let turn = PI * self.radius;
        let d = distance.rem_euclid(2.0 * (self.straight + turn));
        let half = self.straight / 2.0;
        let offset = if d < self.straight {
            Point::new(d - half, -self.radius)
        } else if d < self.straight + turn {
            let angle = (d - self.straight) / self.radius;
            Point::new(half + self.radius * angle.sin(), -self.radius * angle.cos())
        } else if d < 2.0 * self.straight + turn {
            Point::new(half - (d - self.straight - turn), self.radius)
        } else {
            let angle = (d - 2.0 * self.straight - turn) / self.radius;
            Point::new(-half - self.radius * angle.sin(), self.radius * angle.cos())
        };
        self.center + offset
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track_wraps_and_maintains_speed_through_turns() {
        let track = Track {
            center: Point::new(3.0, 7.0),
            straight: 600.0,
            radius: 80.0,
        };
        let loop_length = 2.0 * (track.straight + PI * track.radius);
        let first = track.position(0.0);
        assert_eq!(first, Point::new(-297.0, -73.0));
        assert_eq!(first, track.position(loop_length));
        for step in 0..1700 {
            let d = track.position(f64::from(step + 1)) - track.position(f64::from(step));
            assert!((d.x.hypot(d.y) - 1.0).abs() < 0.00001);
        }
    }

    #[test]
    fn aligned_origin_and_remainder_preserve_fractional_motion() {
        let desired = Point::new(-20.22, 30.36);
        let origin = desired.pixel_aligned(2.0);
        assert_eq!(origin, Point::new(-20.0, 30.5));
        assert_eq!(origin + (desired - origin), desired);
    }

    #[test]
    fn frame_tiers_follow_refresh_and_prioritize_dragging() {
        assert_eq!(Mode::Walk(200).frame_rate(120, false, false), 60);
        assert_eq!(Mode::Walk(200).frame_rate(50, false, false), 50);
        assert_eq!(Mode::Idle.frame_rate(120, false, false), 30);
        assert_eq!(Mode::Still.frame_rate(60, false, true), 10);
        assert_eq!(Mode::Still.frame_rate(60, true, true), 60);
        assert_eq!(Mode::Demo.frame_rate(60, false, false), 60);
    }

    #[test]
    fn sitting_down_animates_until_the_pose_is_held() {
        // The sit clip plays in place at the animation tier.
        assert_eq!(Mode::Pet.frame_rate(60, false, false), 30);
        assert_eq!(Mode::Desktop.frame_rate(120, false, false), 30);
        // Only the finished pose drops to the held tier.
        assert_eq!(Mode::Pet.frame_rate(60, false, true), HELD_RATE);
        // A fade or drag out of the held pose returns to the display rate.
        assert_eq!(Mode::Pet.frame_rate(120, true, true), 60);
        assert_eq!(Mode::Pet.frame_rate(24, false, false), 24);
    }
}
