use crate::motion::Point;

const SIDE_CLEARANCE: f64 = 65.0;
const EDGE_TOLERANCE: f64 = 1e-6;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

impl Rect {
    pub fn from_origin_size(origin: Point, size: Point) -> Self {
        Self {
            left: origin.x,
            top: origin.y,
            right: origin.x + size.x,
            bottom: origin.y + size.y,
        }
    }

    fn origin(self) -> Point {
        Point::new(self.left, self.top)
    }

    pub fn clamp(self, point: Point) -> Point {
        Point::new(
            point.x.clamp(self.left, self.right),
            point.y.clamp(self.top, self.bottom),
        )
    }

    pub fn fits(self, inner: Self) -> bool {
        inner.left >= self.left
            && inner.right <= self.right
            && inner.top >= self.top
            && inner.bottom <= self.bottom
    }

    pub fn center(self) -> Point {
        Point::new(
            (self.left + self.right) * 0.5,
            (self.top + self.bottom) * 0.5,
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Window {
    pub id: u32,
    pub rect: Rect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Top,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceId {
    pub window: Option<u32>,
    pub edge: Edge,
}

pub const GROUND: SurfaceId = SurfaceId {
    window: None,
    edge: Edge::Top,
};

#[derive(Clone, Copy, Debug)]
pub struct Surface {
    pub id: SurfaceId,
    pub origin: Point,
    pub fixed: f64,
    pub start: f64,
    pub end: f64,
}

impl Surface {
    pub fn horizontal(self) -> bool {
        self.id.edge == Edge::Top
    }

    pub fn point(self, along: f64) -> Point {
        if self.horizontal() {
            Point::new(along, self.fixed)
        } else {
            Point::new(self.fixed, along)
        }
    }

    pub fn along(self, point: Point) -> f64 {
        if self.horizontal() { point.x } else { point.y }
    }

    pub fn contains(self, point: Point) -> bool {
        let along = self.along(point);
        let fixed = if self.horizontal() { point.y } else { point.x };
        along >= self.start - EDGE_TOLERANCE
            && along <= self.end + EDGE_TOLERANCE
            && (fixed - self.fixed).abs() <= EDGE_TOLERANCE
    }
}

pub struct World {
    pub bounds: Rect,
    pub surfaces: Vec<Surface>,
    /// The pet size the bounds were built for; pet measurements scale with it.
    pub size: f64,
    pub prop_view: Option<(Rect, f32)>,
    screen: Rect,
    height: f64,
    windows: Vec<Window>,
}

impl World {
    #[cfg(test)]
    pub fn new(screen: Rect, windows: &[Window]) -> Self {
        Self::with_size(screen, windows, 1.0, crate::motion::PET_HEIGHT)
    }

    pub fn with_size(screen: Rect, windows: &[Window], size: f64, height: f32) -> Self {
        let inset = (SIDE_CLEARANCE * size).min((screen.right - screen.left) * 0.5);
        let head_clearance = (f64::from(height) + 8.0) * size;
        let bounds = Rect {
            left: screen.left + inset,
            top: (screen.top + head_clearance).min(screen.bottom),
            right: screen.right - inset,
            bottom: screen.bottom,
        };
        let mut surfaces = vec![Surface {
            id: GROUND,
            origin: screen.origin(),
            fixed: bounds.bottom,
            start: bounds.left,
            end: bounds.right,
        }];
        let mut spans = Vec::new();
        for (index, window) in windows.iter().enumerate() {
            let rect = window.rect;
            if rect.top >= bounds.top && rect.top < bounds.bottom {
                spans.clear();
                spans.push((rect.left.max(bounds.left), rect.right.min(bounds.right)));
                for front in &windows[..index] {
                    let front = front.rect;
                    if front.top <= rect.top && front.bottom > rect.top - head_clearance {
                        subtract(&mut spans, front.left, front.right);
                    }
                }
                append(&mut surfaces, &spans, window, Edge::Top, rect.top);
            }
            for (edge, x) in [(Edge::Left, rect.left), (Edge::Right, rect.right)] {
                if !(bounds.left..=bounds.right).contains(&x) {
                    continue;
                }
                spans.clear();
                spans.push((rect.top.max(bounds.top), rect.bottom.min(bounds.bottom)));
                for front in &windows[..index] {
                    if front.rect.left <= x && front.rect.right >= x {
                        subtract(&mut spans, front.rect.top, front.rect.bottom);
                    }
                }
                append(&mut surfaces, &spans, window, edge, x);
            }
        }
        Self {
            bounds,
            surfaces,
            size,
            prop_view: None,
            screen,
            height: f64::from(height) * size,
            windows: windows.to_vec(),
        }
    }

    pub fn body_height(&self) -> f64 {
        self.height
    }

    pub fn room_for_prop(&self, area: Rect, surface: Surface) -> bool {
        self.prop_view
            .is_none_or(|(viewport, _)| viewport.fits(area))
            && self.room_for_scene(area, surface)
    }

    /// Scenes follow the pet's viewport. Check the whole route against the desktop and
    /// the support, without mistaking the viewport's old location for a desktop edge.
    pub fn room_for_scene(&self, area: Rect, surface: Surface) -> bool {
        // Foot meshes can cross the mathematical support plane by a fraction of a point.
        let above = Rect {
            bottom: area.bottom.min(surface.fixed),
            ..area
        };
        if !self.screen.fits(above) {
            return false;
        }
        if let Some(id) = surface.id.window {
            area.left >= surface.start
                && area.right <= surface.end
                && !self
                    .windows
                    .iter()
                    .take_while(|window| window.id != id)
                    .any(|window| {
                        let r = window.rect;
                        r.left < above.right
                            && r.right > above.left
                            && r.top < above.bottom
                            && r.bottom > above.top
                    })
        } else {
            true
        }
    }

    /// Room for a prop that reaches past `side` (+1 right, -1 left) of the window under it,
    /// with `dip` hanging below that window's top. The top must run to the window's own
    /// side, and that side must be visible right below it; a break left by clipping or a
    /// covering window is not a corner.
    pub fn room_past_side(&self, area: Rect, dip: Rect, surface: Surface, side: f64) -> bool {
        let Some(id) = surface.id.window.filter(|_| surface.horizontal()) else {
            return false;
        };
        let Some(index) = self.windows.iter().position(|window| window.id == id) else {
            return false;
        };
        let rect = self.windows[index].rect;
        let (x, edge) = if side > 0.0 {
            (rect.right, Edge::Right)
        } else {
            (rect.left, Edge::Left)
        };
        let corner = Point::new(x, rect.top);
        let wall = SurfaceId {
            window: Some(id),
            edge,
        };
        let past = if side > 0.0 {
            dip.left > x && area.left >= surface.start
        } else {
            dip.right < x && area.right <= surface.end
        };
        past && surface.contains(corner)
            && self.at(wall, corner).is_some()
            && self.screen.fits(area)
            && self
                .prop_view
                .is_none_or(|(viewport, _)| viewport.fits(area))
            && !self.windows[..index]
                .iter()
                .any(|window| overlaps(window.rect, area))
    }

    pub fn at(&self, id: SurfaceId, point: Point) -> Option<Surface> {
        self.surfaces
            .iter()
            .copied()
            .find(|surface| surface.id == id && surface.contains(point))
    }
}

fn overlaps(a: Rect, b: Rect) -> bool {
    a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
}

fn append(
    surfaces: &mut Vec<Surface>,
    spans: &[(f64, f64)],
    window: &Window,
    edge: Edge,
    fixed: f64,
) {
    surfaces.extend(
        spans
            .iter()
            .filter(|&&(start, end)| end > start)
            .map(|&(start, end)| Surface {
                id: SurfaceId {
                    window: Some(window.id),
                    edge,
                },
                origin: window.rect.origin(),
                fixed,
                start,
                end,
            }),
    );
}

fn subtract(spans: &mut Vec<(f64, f64)>, from: f64, to: f64) {
    for index in (0..spans.len()).rev() {
        let (start, end) = spans[index];
        if from >= end || to <= start {
            continue;
        }
        match (from > start, to < end) {
            (true, true) => {
                spans[index].1 = from;
                spans.insert(index + 1, (to, end));
            }
            (true, false) => spans[index].1 = from,
            (false, true) => spans[index].0 = to,
            (false, false) => {
                spans.remove(index);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: f64, top: f64, right: f64, bottom: f64) -> Rect {
        Rect {
            left,
            top,
            right,
            bottom,
        }
    }

    fn spans(world: &World, id: u32, edge: Edge) -> Vec<(f64, f64)> {
        world
            .surfaces
            .iter()
            .filter(|surface| {
                surface.id
                    == SurfaceId {
                        window: Some(id),
                        edge,
                    }
            })
            .map(|surface| (surface.start, surface.end))
            .collect()
    }

    #[test]
    fn an_empty_desktop_has_no_climbable_sides() {
        let screen = rect(-1000.0, 24.0, 0.0, 800.0);
        for size in [0.75, 1.0, 1.25] {
            let world = World::with_size(screen, &[], size, crate::motion::PET_HEIGHT);
            assert_eq!(world.surfaces.len(), 1);
            let ground = world.surfaces[0];
            assert_eq!(ground.id, GROUND);
            assert_eq!(ground.start, screen.left + SIDE_CLEARANCE * size);
            assert_eq!(ground.end, screen.right - SIDE_CLEARANCE * size);
        }
    }

    #[test]
    fn clips_top_headroom_and_sides_against_only_windows_above_it() {
        let screen = rect(0.0, 24.0, 1000.0, 800.0);
        let target = Window {
            id: 10,
            rect: rect(180.0, 480.0, 700.0, 720.0),
        };
        let across_top = Window {
            id: 11,
            rect: rect(350.0, 435.0, 460.0, 565.0),
        };
        let just_above = Window {
            id: 12,
            rect: rect(530.0, 360.0, 610.0, 455.0),
        };
        let across_side = Window {
            id: 13,
            rect: rect(620.0, 555.0, 755.0, 650.0),
        };
        let behind = Window {
            id: 14,
            rect: rect(75.0, 200.0, 975.0, 800.0),
        };
        let world = World::new(
            screen,
            &[across_top, just_above, across_side, target, behind],
        );
        assert_eq!(
            spans(&world, 10, Edge::Top),
            [(180.0, 350.0), (460.0, 530.0), (610.0, 700.0)]
        );
        assert_eq!(spans(&world, 10, Edge::Left), [(480.0, 720.0)]);
        assert_eq!(
            spans(&world, 10, Edge::Right),
            [(480.0, 555.0), (650.0, 720.0)]
        );
        let flipped = World::new(screen, &[behind, target]);
        for edge in [Edge::Top, Edge::Left, Edge::Right] {
            assert!(spans(&flipped, 10, edge).is_empty());
        }
    }

    #[test]
    fn maximized_top_has_no_headroom_and_edges_clip_to_usable_screen() {
        let screen = rect(-1000.0, 24.0, 0.0, 800.0);
        let maximized = Window {
            id: 1,
            rect: screen,
        };
        let crossing = Window {
            id: 2,
            rect: rect(-875.0, 560.0, 230.0, 910.0),
        };
        let world = World::new(screen, &[crossing, maximized]);
        assert!(spans(&world, 1, Edge::Top).is_empty());
        assert_eq!(spans(&world, 2, Edge::Top), [(-875.0, -65.0)]);
        assert_eq!(spans(&world, 2, Edge::Left), [(560.0, 800.0)]);
        assert!(spans(&world, 2, Edge::Right).is_empty());
    }
}
