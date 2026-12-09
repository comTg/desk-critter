//! Small, foot-anchored scene effects. Coordinates are in body heights (Y up).
use bytemuck::{Pod, Zeroable};
use glam::Vec2;
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SceneArt {
    Rain { elapsed: f32, facing: f32 },
    Door { open: f32, offset: f32 },
}

pub(crate) const MAX_VERTICES: usize = 1024;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct ArtVertex {
    pub position: [f32; 2],
    color: [u8; 4],
}

type Color = [u8; 3];

struct Painter<'a> {
    vertices: &'a mut Vec<ArtVertex>,
    opacity: f32,
}

impl Painter<'_> {
    fn vertex(&self, position: Vec2, tint: Color, alpha: f32) -> ArtVertex {
        let a = (alpha * self.opacity).clamp(0.0, 1.0);
        let [r, g, b] = tint.map(|value| (f32::from(value) * a).round() as u8);
        ArtVertex {
            position: position.to_array(),
            color: [r, g, b, (255.0 * a).round() as u8],
        }
    }

    fn polygon(&mut self, center: Vec2, ring: &[Vec2], color: Color, alpha: f32) {
        self.shaded_polygon(center, ring, color, color, alpha);
    }

    fn shaded_polygon(&mut self, center: Vec2, ring: &[Vec2], fill: Color, rim: Color, alpha: f32) {
        let center = self.vertex(center, fill, alpha);
        for (&a, &b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
            let a = self.vertex(a, rim, alpha);
            let b = self.vertex(b, rim, alpha);
            self.vertices.extend_from_slice(&[center, a, b]);
        }
    }

    fn quad(&mut self, points: [Vec2; 4], color: Color, alpha: f32) {
        self.tint_quad(points, [color; 4], alpha);
    }

    fn tint_quad(&mut self, points: [Vec2; 4], colors: [Color; 4], alpha: f32) {
        let [a, b, c, d] = std::array::from_fn(|i| self.vertex(points[i], colors[i], alpha));
        self.vertices.extend_from_slice(&[a, b, c, a, c, d]);
    }

    fn drop(&mut self, tail: Vec2, tip: Vec2, width: f32, alpha: f32) {
        let dir = (tip - tail).normalize_or_zero();
        let flank = Vec2::new(-dir.y, dir.x) * width;
        let shoulder = tip - dir * ((tip - tail).length() * 0.18).min(width);
        let tail = self.vertex(tail, [126, 169, 191], alpha * 0.20);
        let left = self.vertex(shoulder + flank, [170, 214, 225], alpha);
        let right = self.vertex(shoulder - flank, [51, 109, 148], alpha * 0.90);
        let end = self.vertex(tip, [104, 164, 195], alpha);
        self.vertices
            .extend_from_slice(&[tail, left, right, left, end, right]);
    }

    fn stroke(&mut self, from: Vec2, to: Vec2, width: f32, color: Color, alpha: f32) {
        let d = (to - from).normalize_or_zero();
        let n = Vec2::new(-d.y, d.x) * width * 0.5;
        self.quad([from + n, from - n, to - n, to + n], color, alpha);
    }

    fn ellipse(&mut self, center: Vec2, radii: Vec2, color: Color, alpha: f32) {
        let ring: [Vec2; 12] = std::array::from_fn(|i| {
            let angle = i as f32 * std::f32::consts::TAU / 12.0;
            center + Vec2::from_angle(angle) * radii
        });
        self.polygon(center, &ring, color, alpha);
    }
}

/// Draw-order split: room/rain behind the body, door frame/leaf and splashes in front.
pub(crate) fn build(
    art: SceneArt,
    roof: Option<RainRoof>,
    vertices: &mut Vec<ArtVertex>,
) -> [Range<u32>; 2] {
    vertices.clear();
    let mut p = Painter {
        vertices,
        opacity: 1.0,
    };
    let split = match art {
        SceneArt::Rain { elapsed, facing } => rain(&mut p, elapsed, facing, roof),
        SceneArt::Door { open, offset } => door(&mut p, open, offset),
    };
    debug_assert!(p.vertices.len() <= MAX_VERTICES);
    [0..split as u32, split as u32..p.vertices.len() as u32]
}

/// The opaque triangles in front of the actor can cover parts of its hit capsules.
pub(crate) fn covers(vertices: &[ArtVertex], point: Vec2) -> bool {
    point.x.abs() < 1.0
        && (0.0..1.15).contains(&point.y)
        && vertices.as_chunks::<3>().0.iter().any(|triangle| {
            if triangle.iter().any(|vertex| vertex.color[3] != 255) {
                return false;
            }
            let a = Vec2::from(triangle[0].position);
            let b = Vec2::from(triangle[1].position);
            let c = Vec2::from(triangle[2].position);
            let area = (b - a).perp_dot(c - a);
            area.abs() > f32::EPSILON
                && [
                    (b - a).perp_dot(point - a),
                    (c - b).perp_dot(point - b),
                    (a - c).perp_dot(point - c),
                ]
                .into_iter()
                .all(|edge| area.signum() * edge >= 0.0)
        })
}

const RUN: f32 = crate::scene::RAIN_RUN as f32;
const CATCH: f32 = crate::scene::RAIN_CATCH as f32;
const POUR: f32 = crate::scene::RAIN_DRENCH as f32;
const CLEAR: f32 = crate::scene::RAIN_CLEAR as f32;
const END: f32 = crate::scene::RAIN_END as f32;
const RAIN_EDGE: f32 = 1.04;

fn smooth(a: f32, b: f32, t: f32) -> f32 {
    let k = ((t - a) / (b - a)).clamp(0.0, 1.0);
    k * k * (3.0 - 2.0 * k)
}

pub(crate) fn rain_slant(facing: f32) -> f32 {
    0.22 * facing.signum()
}

/// The canopy profile projected on screen, with left/right extrema measured
/// perpendicular to the rain paths (x - y * slant).
#[derive(Clone, Copy, Debug)]
pub(crate) struct RainRoof {
    pub left: Vec2,
    pub top: Vec2,
    pub right: Vec2,
}

impl RainRoof {
    fn intercept(self, column: f32, slant: f32) -> Option<f32> {
        let coordinate = |point: Vec2| point.x - point.y * slant;
        // Pad by the widest streak's half-width including its contrasting edge.
        let left = coordinate(self.left) - 0.014;
        let right = coordinate(self.right) + 0.014;
        if !(left..=right).contains(&column) {
            return None;
        }
        let top = coordinate(self.top);
        let (a, b, from, to) = if column < top {
            (left, top, self.left.y, self.top.y)
        } else {
            (top, right, self.top.y, self.right.y)
        };
        Some(from + (to - from) * ((column - a) / (b - a).max(0.001)) + 0.014)
    }
}

struct RainBeat {
    drops: usize,
    speed: f32,
    length: f32,
    alpha: f32,
}

fn rain_beat(t: f32) -> RainBeat {
    if (POUR..CLEAR).contains(&t) {
        RainBeat {
            drops: 43,
            speed: 2.75,
            length: 0.22,
            alpha: 0.91,
        }
    } else {
        RainBeat {
            drops: if t < CLEAR { 12 } else { 0 },
            speed: 0.91,
            length: 0.055,
            alpha: smooth(0.08, 0.45, t) * 0.83,
        }
    }
}

fn noise(seed: usize) -> f32 {
    let mut mixed = (seed as u32).wrapping_add(0x9e37_79b9);
    mixed = (mixed ^ (mixed >> 16)).wrapping_mul(0x7feb_352d);
    mixed = (mixed ^ (mixed >> 15)).wrapping_mul(0x846c_a68b);
    ((mixed ^ (mixed >> 16)) >> 16) as f32 / 65_536.0
}

fn rain(p: &mut Painter<'_>, t: f32, facing: f32, roof: Option<RainRoof>) -> usize {
    if !(0.0..END).contains(&t) {
        return 0;
    }
    let direction = facing.signum();
    let slant = rain_slant(facing);
    let roof = (t >= RUN).then(|| {
        roof.filter(|r| r.right.x - r.left.x > 0.24)
            .unwrap_or(RainRoof {
                left: Vec2::new(-0.37 + 0.09 * direction, 1.04),
                top: Vec2::new(0.09 * direction, 1.23),
                right: Vec2::new(0.37 + 0.09 * direction, 1.04),
            })
    });
    // It lingers behind while the frog pats its chest, then slides over just in time.
    let catch = smooth(CATCH, POUR, t);
    let arrived = smooth(0.0, 0.66, t);
    let running = smooth(RUN, 1.24, t);
    let drift = smooth(CLEAR, END, t);
    let leaving = 1.0 - drift;
    let trailing = -(0.54 * (1.0 - arrived) + 0.40 * running) * direction;
    // The cloud follows the frog, not the animated wobble of the canopy.
    let cloud_x = trailing * (1.0 - catch) + direction * (0.08 * catch + 0.28 * drift);
    let cloud_y = 1.32 + 0.012 * drift + 0.012 * (t * 9.0).sin();
    p.opacity = smooth(0.0, 0.29, t) * leaving;
    if p.opacity <= 0.0 {
        return 0;
    }
    let wet = rain_beat(t);
    let heavy = (POUR..CLEAR).contains(&t);
    let start = cloud_y + 0.008;
    for i in 0..wet.drops {
        let spread = noise(i * 3);
        let length = wet.length * (0.75 + noise(i * 3 + 1) * 0.5);
        let travel = start + length - 0.035;
        let fall = (noise(i * 3 + 2) + t * wet.speed / travel).fract() * travel;
        let head = start - fall;
        let column = match roof {
            // A few drops slide off each outside edge, leaving two visible curtains.
            Some(r) if heavy && i >= 15 => {
                let edge = if i.is_multiple_of(2) { r.left } else { r.right };
                let side = if i.is_multiple_of(2) { -1.0 } else { 1.0 };
                edge.x - slant * edge.y + side * (0.026 + spread * 0.32)
            }
            _ => cloud_x - slant * start + (spread - 0.5) * if heavy { 0.87 } else { 0.66 },
        };
        let stop = roof
            .and_then(|r| r.intercept(column, slant))
            .unwrap_or(0.035);
        let mut high = (head + length).min(start);
        let mut low = head.max(stop);
        // Trim at the local effect bounds without bending a rain path around
        // the dry zone. Leave room for the darker outline around each streak.
        let side_limit = RAIN_EDGE - 0.022;
        if slant != 0.0 {
            let a = (-side_limit - column) / slant;
            let b = (side_limit - column) / slant;
            low = low.max(a.min(b));
            high = high.min(a.max(b));
        }
        if high - low < 0.011 {
            continue;
        }
        let point = |y: f32| Vec2::new(column + slant * y, y);
        let variation = noise(i * 7 + 137);
        let width = if heavy {
            0.006 + variation * 0.008
        } else {
            0.007 + variation * 0.004
        };
        p.drop(
            point(high),
            point(low),
            width,
            wet.alpha * (0.59 + variation * 0.41),
        );
    }

    cloud(p, Vec2::new(cloud_x, cloud_y), heavy);
    let pulse = (1.0 - ((t - 0.52) / 0.031).abs())
        .max(0.0)
        .max((1.0 - ((t - 0.58) / 0.025).abs()).max(0.0) * 0.8);
    if pulse > 0.0 {
        // A warm little bolt peeks from the cloud; the clear color never changes.
        let base = Vec2::new(cloud_x + direction * 0.25, cloud_y + 0.047);
        let point = |dx, dy| base + Vec2::new(direction * dx, dy);
        p.quad(
            [
                point(0.0, 0.0),
                point(0.045, 0.005),
                point(0.083, -0.071),
                point(0.046, -0.081),
            ],
            [249, 211, 137],
            pulse,
        );
        p.quad(
            [
                point(0.046, -0.067),
                point(0.094, -0.061),
                point(0.149, -0.151),
                point(0.070, -0.097),
            ],
            [255, 231, 167],
            pulse,
        );
    }

    let split = p.vertices.len();
    if let Some(r) = roof.filter(|_| heavy) {
        for (j, (edge, side)) in [(r.left, -1.0), (r.right, 1.0)].into_iter().enumerate() {
            for i in 0..5 {
                let phase = ((t - POUR) * (4.1 + i as f32 * 0.49) + noise(i + j * 5)).fract();
                let height = phase * (1.0 - phase) * (0.34 + noise(i + j * 11) * 0.29);
                let x = (edge.x + side * (0.028 + phase * (0.09 + i as f32 * 0.013)))
                    .clamp(-RAIN_EDGE + 0.035, RAIN_EDGE - 0.035);
                let root = Vec2::new(x, (edge.y + height).clamp(0.02, 1.55));
                let tip = Vec2::new(
                    (x + side * 0.022).clamp(-RAIN_EDGE + 0.015, RAIN_EDGE - 0.015),
                    root.y + 0.029 - phase * 0.032,
                );
                let alpha = (1.0 - phase) * 0.91;
                p.drop(root, tip, 0.0065, alpha);
            }
        }
    }
    split
}

fn cloud(p: &mut Painter<'_>, center: Vec2, heavy: bool) {
    // Round the single silhouette, then light it like three soft clay lobes.
    const HULL: [(f32, f32); 24] = [
        (-0.324, 0.036),
        (-0.322, 0.092),
        (-0.292, 0.141),
        (-0.243, 0.166),
        (-0.195, 0.162),
        (-0.171, 0.140),
        (-0.146, 0.204),
        (-0.102, 0.240),
        (-0.050, 0.247),
        (0.003, 0.238),
        (0.055, 0.203),
        (0.082, 0.152),
        (0.130, 0.182),
        (0.185, 0.181),
        (0.238, 0.149),
        (0.262, 0.096),
        (0.313, 0.071),
        (0.331, 0.023),
        (0.312, -0.024),
        (0.258, -0.058),
        (0.167, -0.067),
        (0.057, -0.054),
        (-0.092, -0.062),
        (-0.249, -0.040),
    ];
    let outline: [Vec2; 48] = std::array::from_fn(|i| {
        let (x, y) = HULL[i / 2];
        let (nx, ny) = HULL[(i / 2 + 1) % HULL.len()];
        center + Vec2::new(x, y).lerp(Vec2::new(nx, ny), if i % 2 == 0 { 0.22 } else { 0.78 })
    });
    let focal = center + Vec2::new(-0.07, 0.123);
    let inside = outline.map(|point| focal + (point - focal) * 0.964);
    let (shade, lit, top, bottom): (Color, Color, Color, Color) = if heavy {
        (
            [61, 72, 93],
            [154, 167, 185],
            [135, 150, 175],
            [76, 89, 114],
        )
    } else {
        (
            [103, 116, 137],
            [215, 222, 228],
            [198, 210, 223],
            [131, 151, 174],
        )
    };
    p.polygon(focal, &outline, shade, 0.90);
    let color = |point: Vec2| {
        let t = ((point.y - center.y + 0.046) / 0.30).clamp(0.0, 1.0);
        std::array::from_fn(|i| (f32::from(bottom[i]) * (1.0 - t) + f32::from(top[i]) * t) as u8)
    };
    let light = p.vertex(focal, lit, 1.0);
    for (&a, &b) in inside.iter().zip(inside.iter().cycle().skip(1)) {
        let edge = [p.vertex(a, color(a), 1.0), p.vertex(b, color(b), 1.0)];
        p.vertices.extend_from_slice(&[light, edge[0], edge[1]]);
    }
    // The left and right shoulders catch a broad, subtle softbox highlight.
    for (offset, radius, strength) in [(-0.233, 0.060, 0.38), (0.158, 0.070, 0.47)] {
        let center = center + Vec2::new(offset, 0.101);
        let ring: [Vec2; 12] = std::array::from_fn(|i| {
            center
                + Vec2::from_angle(i as f32 * std::f32::consts::TAU / 12.0)
                    * Vec2::new(radius, 0.046)
        });
        let light = p.vertex(center + Vec2::new(-0.009, 0.015), lit, strength);
        for (&a, &b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
            let edge = [p.vertex(a, lit, 0.0), p.vertex(b, lit, 0.0)];
            p.vertices.extend_from_slice(&[light, edge[0], edge[1]]);
        }
    }
}

fn arch(left: f32, right: f32, bottom: f32, shoulder: f32, top: f32) -> [Vec2; 19] {
    std::array::from_fn(|i| match i {
        0 => Vec2::new(right, bottom),
        18 => Vec2::new(left, bottom),
        _ => {
            let angle = (i - 1) as f32 * std::f32::consts::PI / 16.0;
            Vec2::new(
                (left + right) * 0.5 + (right - left) * 0.5 * angle.cos(),
                shoulder + (top - shoulder) * angle.sin(),
            )
        }
    })
}

fn door(p: &mut Painter<'_>, open: f32, offset: f32) -> usize {
    let x = Vec2::new(offset, 0.0);
    let opening = open.clamp(0.0, 1.0);
    let frame = arch(-0.30, 0.30, 0.016, 0.835, 1.14);
    let molding = arch(-0.275, 0.275, 0.031, 0.835, 1.114);
    let room = arch(-0.222, 0.222, 0.038, 0.827, 1.057);
    let place = |point| point + x;

    p.shaded_polygon(
        place(Vec2::new(0.0, 0.55)),
        &room.map(place),
        [92, 110, 101],
        [41, 62, 63],
        1.0,
    );
    p.tint_quad(
        [
            place(Vec2::new(-0.222, 0.039)),
            place(Vec2::new(0.222, 0.039)),
            place(Vec2::new(0.117, 0.189)),
            place(Vec2::new(-0.117, 0.189)),
        ],
        [
            [211, 171, 118],
            [187, 142, 94],
            [92, 96, 77],
            [115, 117, 91],
        ],
        1.0,
    );
    let split = p.vertices.len();

    // A soft bevel on the arch, with the highlight concentrated at the upper left.
    let lit = |pt: Vec2| {
        let t = (0.56 * pt.y + 0.26 - pt.x * 0.55).clamp(0.0, 1.0);
        [
            (115.0 + 96.0 * t) as u8,
            (150.0 + 68.0 * t) as u8,
            (119.0 + 59.0 * t) as u8,
        ]
    };
    for ((outer, bevel), inner) in frame
        .windows(2)
        .zip(molding.windows(2))
        .zip(room.windows(2))
    {
        let [a, b] = [outer[0], outer[1]];
        let [c, d] = [bevel[0], bevel[1]];
        let [e, f] = [inner[0], inner[1]];
        p.tint_quad(
            [a, b, d, c].map(place),
            [[62, 87, 78], [62, 87, 78], lit(d), lit(c)],
            1.0,
        );
        p.tint_quad(
            [c, d, f, e].map(place),
            [lit(c), lit(d), [86, 127, 110], [86, 127, 110]],
            1.0,
        );
    }

    // Hinge at the right rail. Cosine foreshortens the mint leaf; a small
    // perspective shear separates the moving latch from the fixed hinge.
    let angle = opening * 1.91;
    let (sin, cos) = angle.sin_cos();
    let project = |point: Vec2| {
        let u = point.x - 0.231;
        x + Vec2::new(0.231 + u * cos, point.y + u * sin * (point.y - 0.51) * 0.30)
    };
    let border = arch(-0.231, 0.231, 0.042, 0.827, 1.063);
    let face = arch(-0.216, 0.215, 0.058, 0.822, 1.038);
    let panel = arch(-0.160, 0.160, 0.121, 0.386, 0.494);
    let origin = Vec2::new(-0.03, 0.63);
    p.stroke(
        project(border[0]),
        project(border[border.len() - 1]),
        0.019,
        [71, 104, 90],
        1.0,
    );
    p.polygon(project(origin), &border.map(project), [65, 101, 90], 1.0);
    let (fill, rim, inset) = if cos >= 0.0 {
        ([157, 197, 173], [80, 137, 119], [108, 158, 134])
    } else {
        ([144, 176, 154], [74, 121, 107], [98, 144, 127])
    };
    p.shaded_polygon(project(origin), &face.map(project), fill, rim, 1.0);
    p.shaded_polygon(
        project(Vec2::new(-0.015, 0.31)),
        &panel.map(project),
        fill,
        inset,
        1.0,
    );
    if cos > 0.05 {
        // An inset porcelain medallion and a small raised leaf, carried by the moving panel.
        let at = Vec2::new(0.0, 0.724);
        for (radius, color) in [(0.119, [90, 139, 123]), (0.105, [227, 221, 171])] {
            let points: [Vec2; 16] = std::array::from_fn(|i| {
                project(at + Vec2::from_angle(i as f32 * std::f32::consts::TAU / 16.0) * radius)
            });
            p.polygon(project(at), &points, color, 1.0);
        }
        let leaf = [
            (-0.06, -0.052),
            (-0.058, 0.002),
            (-0.019, 0.048),
            (0.066, 0.060),
            (0.055, -0.005),
            (0.008, -0.045),
        ];
        let leaf = leaf.map(|(x, y)| project(at + Vec2::new(x, y)));
        p.shaded_polygon(project(at), &leaf, [125, 160, 100], [95, 135, 88], 1.0);
        p.stroke(
            project(at + Vec2::new(-0.056, -0.048)),
            project(at + Vec2::new(0.038, 0.034)),
            0.008 * cos,
            [220, 218, 160],
            0.95,
        );
    }
    let knob = project(Vec2::new(-0.147, 0.492));
    p.ellipse(knob, Vec2::new(0.031, 0.038), [65, 59, 46], 1.0);
    p.ellipse(
        knob + Vec2::new(-0.004, 0.005),
        Vec2::new(0.022, 0.025),
        [229, 183, 100],
        1.0,
    );
    p.ellipse(
        knob + Vec2::new(-0.009, 0.014),
        Vec2::new(0.008, 0.008),
        [255, 228, 157],
        1.0,
    );

    let sill = |left, right, bottom, top| {
        [
            Vec2::new(left, bottom),
            Vec2::new(right, bottom),
            Vec2::new(right, top),
            Vec2::new(left, top),
        ]
        .map(place)
    };
    p.tint_quad(
        sill(-0.316, 0.316, 0.005, 0.062),
        [
            [102, 86, 67],
            [96, 80, 65],
            [196, 161, 113],
            [230, 197, 144],
        ],
        1.0,
    );
    p.quad(sill(-0.291, 0.291, 0.048, 0.060), [231, 201, 155], 1.0);
    split
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downpour_starts_in_one_frame_and_stops_at_the_clear_beat() {
        let before = rain_beat(POUR - 0.001);
        let after = rain_beat(POUR);
        assert!(after.drops > 3 * before.drops);
        assert!(after.speed > 3.0 * before.speed);
        assert!(after.length > 3.0 * before.length);
        assert_eq!(rain_beat(CLEAR).drops, 0);
    }

    #[test]
    fn closed_leaf_blocks_body_hits_but_the_open_room_does_not() {
        let mut vertices = Vec::with_capacity(MAX_VERTICES);
        let center = Vec2::new(0.0, 0.55);
        for (open, blocks_center) in [(0.0, true), (1.0, false)] {
            let [_, front] = build(SceneArt::Door { open, offset: 0.0 }, None, &mut vertices);
            let panels = &vertices[front.start as usize..front.end as usize];
            assert_eq!(covers(panels, center), blocks_center);
            assert!(covers(panels, Vec2::new(-0.25, 0.55)));
            assert!(!covers(panels, Vec2::new(-0.45, 0.55)));
        }
    }

    #[test]
    fn canopy_intercepts_slanted_rain_on_both_sides_of_its_peak() {
        let roof = RainRoof {
            left: Vec2::new(-0.4, 1.1),
            top: Vec2::new(0.0, 1.3),
            right: Vec2::new(0.35, 1.04),
        };
        for slant in [rain_slant(1.0), rain_slant(-1.0)] {
            assert!(roof.intercept(-0.19 - slant * 1.2, slant).unwrap() >= 1.1);
            assert!(roof.intercept(0.18 - slant * 1.15, slant).unwrap() >= 1.04);
            assert!(roof.intercept(-0.7 - slant, slant).is_none());
            assert!(roof.intercept(0.7 - slant, slant).is_none());
        }
    }

    #[test]
    fn sampled_scenes_are_local_and_fit_the_reusable_buffer() {
        let mut vertices = Vec::with_capacity(MAX_VERTICES);
        let centiseconds = |seconds: f64| (seconds * 100.0).round() as usize;
        let heavy = centiseconds(crate::scene::RAIN_DRENCH)..centiseconds(crate::scene::RAIN_CLEAR);
        for i in 0..=centiseconds(crate::scene::RAIN_END) {
            for facing in [-1.0, 1.0] {
                let ranges = build(
                    SceneArt::Rain {
                        elapsed: i as f32 / 100.0,
                        facing,
                    },
                    None,
                    &mut vertices,
                );
                assert!(
                    vertices
                        .iter()
                        .all(|v| v.position[0].abs() <= 1.04
                            && (0.0..=1.59).contains(&v.position[1]))
                );
                assert_eq!(ranges[1].is_empty(), !heavy.contains(&i));
            }
        }
        for i in 0..=100 {
            let ranges = build(
                SceneArt::Door {
                    open: i as f32 / 100.0,
                    offset: 0.0,
                },
                None,
                &mut vertices,
            );
            assert!(ranges.iter().all(|range| !range.is_empty()));
            assert!(
                vertices
                    .iter()
                    .all(|v| (-0.32..=0.44).contains(&v.position[0])
                        && (0.0..=1.18).contains(&v.position[1]))
            );
        }
        assert_eq!(vertices.capacity(), MAX_VERTICES);
    }
}
