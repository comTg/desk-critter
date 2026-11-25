use std::f64::consts::PI;
use std::ops::{Add, Sub};
use std::time::Duration;

pub const WINDOW_SIZE: f64 = 320.0;
pub const PET_HEIGHT: f32 = 140.0;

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
}

impl Mode {
    pub fn frame_period(self, refresh_hz: u32, dragging: bool) -> Duration {
        let limit = match (self, dragging) {
            (Self::Walk(_) | Self::Demo, _) | (_, true) => 60,
            (Self::Pet | Self::Desktop | Self::Idle, false) => 30,
            (Self::Still, false) => 10,
        };
        Duration::from_secs(1) / refresh_hz.min(limit).max(1)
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
        let hz = |frequency| Duration::from_secs(1) / frequency;
        assert_eq!(Mode::Walk(200).frame_period(120, false), hz(60));
        assert_eq!(Mode::Walk(200).frame_period(50, false), hz(50));
        assert_eq!(Mode::Idle.frame_period(120, false), hz(30));
        assert_eq!(Mode::Still.frame_period(60, false), hz(10));
        assert_eq!(Mode::Still.frame_period(60, true), hz(60));
    }
}
