use crate::motion::Point;
use crate::world::Rect;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PropKind {
    Cola,
    Magnifier,
    Umbrella,
    Fan,
    Handkerchief,
    Fishing,
    Cups,
    /// M22: blowing bubbles with a wand.
    Bubbles,
    /// M22: skipping rope, until the third jump trips it up.
    JumpRope,
    /// M22: sunglasses on, lying back on a window top.
    Sunbathe,
}

impl PropKind {
    pub const ALL: [Self; 10] = [
        Self::Cola,
        Self::Magnifier,
        Self::Umbrella,
        Self::Fan,
        Self::Handkerchief,
        Self::Fishing,
        Self::Cups,
        Self::Bubbles,
        Self::JumpRope,
        Self::Sunbathe,
    ];
    pub const COUNT: usize = Self::ALL.len();

    pub const fn name(self) -> &'static str {
        match self {
            Self::Cola => "cola",
            Self::Magnifier => "magnifier",
            Self::Umbrella => "umbrella",
            Self::Fan => "fan",
            Self::Handkerchief => "handkerchief",
            Self::Fishing => "fishing",
            Self::Cups => "cups",
            Self::Bubbles => "bubbles",
            Self::JumpRope => "jump-rope",
            Self::Sunbathe => "sunbathe",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct PropPhase {
    pub kind: PropKind,
    pub elapsed: f64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Sweep {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

impl Sweep {
    pub fn project(self, feet: Point, yaw: f32, size: f64) -> Rect {
        let (sin, cos) = yaw.sin_cos();
        let axis = |index: usize, factor: f32| {
            let a = self.min[index] * f64::from(factor) * size;
            let b = self.max[index] * f64::from(factor) * size;
            (a.min(b), a.max(b))
        };
        let (left_x, right_x) = axis(0, cos);
        let (left_z, right_z) = axis(2, sin);
        Rect {
            left: feet.x + left_x + left_z,
            right: feet.x + right_x + right_z,
            top: feet.y - self.max[1] * size,
            bottom: feet.y - self.min[1] * size,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PropMotion {
    pub seconds: f64,
    /// Everything the clip draws, in points at medium size from the feet.
    pub sweep: Sweep,
    /// The part that hangs below the support, as a fishing line past a window's side.
    pub dip: Option<Sweep>,
}
