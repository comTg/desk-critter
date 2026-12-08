//! Scene timing and placement, expressed in the pet's desktop coordinates.
use crate::motion::Point;
use crate::scene_art::SceneArt;
use crate::world::{Edge, GROUND, Rect, Surface, SurfaceId, World};

pub const RAIN_RUN: f64 = 0.9;
pub const RAIN_STOP: f64 = 2.7;
pub const RAIN_DRENCH: f64 = 3.35;
pub const RAIN_CLEAR: f64 = 4.4;
pub const RAIN_END: f64 = 5.3;
pub const RAIN_TRAVEL: f64 = 1.12;
pub const DOOR_ENTER_END: f64 = 1.65;
pub const DOOR_DARK: f64 = 2.72;
pub const DOOR_TRANSFER: f64 = 2.92;
pub const DOOR_EXIT: f64 = 3.08;
pub const DOOR_EXIT_LENGTH: f64 = 1.4;
pub const DOOR_END: f64 = DOOR_EXIT + DOOR_EXIT_LENGTH;

#[derive(Clone, Copy, Debug)]
pub struct DoorSite {
    id: SurfaceId,
    origin: Point,
    x: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct Portal {
    pub entry: DoorSite,
    pub exit: DoorSite,
    pub elapsed: f64,
    pub returning: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Cue {
    pub action: &'static str,
    pub animation_time: f64,
    pub visible: bool,
    pub art: Option<SceneArt>,
    /// Where to place the foot relative to the door, in body heights.
    pub offset: f64,
}

fn progress(elapsed: f64, start: f64, end: f64) -> f64 {
    ((elapsed - start) / (end - start)).clamp(0.0, 1.0)
}

fn ease(t: f64) -> f64 {
    t * t * (3.0 - 2.0 * t)
}

pub fn rain_distance(elapsed: f64) -> f64 {
    // A short acceleration/deceleration keeps most of the stride at a steady speed.
    let t = progress(elapsed, RAIN_RUN, RAIN_STOP);
    let ramp = 0.13;
    let n = if t < ramp {
        t * t / (2.0 * ramp)
    } else if t > 1.0 - ramp {
        1.0 - ramp - (1.0 - t).powi(2) / (2.0 * ramp)
    } else {
        t - ramp * 0.5
    };
    RAIN_TRAVEL * n / (1.0 - ramp)
}

pub fn rain_yaw(elapsed: f64, facing: f32, walk_yaw: f32) -> f32 {
    let run = ease(progress(elapsed, 0.7, 1.15)) * (1.0 - ease(progress(elapsed, 2.55, 2.95)));
    let glance = ease(progress(elapsed, 2.65, 3.02)) * (1.0 - ease(progress(elapsed, 3.12, 3.55)));
    facing * (0.28 + (walk_yaw - 0.28) * run as f32 - 0.70 * glance as f32)
}

pub fn rain_cue(elapsed: f64, facing: f32) -> Cue {
    Cue {
        action: "rain",
        animation_time: elapsed,
        visible: true,
        art: Some(SceneArt::Rain {
            elapsed: elapsed as f32,
            facing,
        }),
        offset: f64::from(facing) * rain_distance(elapsed),
    }
}

pub fn door_cue(elapsed: f64) -> Cue {
    let entering = elapsed < DOOR_EXIT;
    let t = if entering {
        elapsed
    } else {
        elapsed - DOOR_EXIT
    };
    let (open, offset, visible) = if entering {
        let open = ease(progress(t, 0.24, 0.65)) * (1.0 - ease(progress(t, 1.22, DOOR_ENTER_END)));
        let offset = -0.52 + 0.53 * ease(progress(t, 0.65, 1.39));
        // Keep the pet behind the door until the closing leaf covers the opening.
        (open, offset, t < 1.58)
    } else {
        let open = ease(progress(t, 0.04, 0.49)) * (1.0 - ease(progress(t, 1.02, 1.4)));
        let offset = 0.52 * ease(progress(t, 0.55, 1.22));
        (open, offset, t >= 0.27)
    };
    let art = (!(DOOR_DARK..DOOR_EXIT).contains(&elapsed)).then_some(SceneArt::Door {
        open: open as f32,
        offset: -offset as f32,
    });
    Cue {
        action: if entering { "door-enter" } else { "door-exit" },
        animation_time: if entering { t.min(DOOR_ENTER_END) } else { t },
        visible,
        art,
        offset,
    }
}

fn viewport_fits(world: &World, half_width: f64, top: f64) -> bool {
    world.prop_view.is_none_or(|(view, _)| {
        let h = world.body_height();
        view.right - view.left >= 2.0 * half_width * h
            && view.bottom - view.top >= 2.0 * (top - 0.5) * h
    })
}

pub fn rain_room(world: &World, ground: Surface, start: Point, end: f64) -> bool {
    let h = world.body_height();
    viewport_fits(world, 1.04, 1.59)
        && ground.id == GROUND
        && ground.contains(start)
        && ground.contains(ground.point(end))
        && world.room_for_scene(
            Rect {
                left: start.x.min(end) - 1.04 * h,
                right: start.x.max(end) + 1.04 * h,
                top: start.y - 1.59 * h,
                bottom: start.y,
            },
            ground,
        )
}

impl DoorSite {
    fn new(surface: Surface, x: f64) -> Self {
        Self {
            id: surface.id,
            origin: surface.origin,
            x: x - surface.origin.x,
        }
    }

    pub fn resolve(self, world: &World) -> Option<(Surface, Point)> {
        if !viewport_fits(world, 0.99, 1.18) {
            return None;
        }
        let height = world.body_height();
        world.surfaces.iter().copied().find_map(|surface| {
            if surface.id != self.id {
                return None;
            }
            let shift = surface.origin - self.origin;
            if shift.x.hypot(shift.y) > height {
                return None;
            }
            let anchor = surface.point(surface.origin.x + self.x);
            let area = Rect {
                left: anchor.x - 0.92 * height,
                right: anchor.x + 0.92 * height,
                top: anchor.y - 1.18 * height,
                bottom: anchor.y,
            };
            world
                .room_for_scene(area, surface)
                .then_some((surface, anchor))
        })
    }
}

pub fn plan_portal(world: &World, surface: Surface, feet: Point) -> Option<Portal> {
    let source = surface.id.window?;
    let height = world.body_height();
    let entry = DoorSite::new(surface, feet.x + 0.52 * height);
    let (_, from) = entry.resolve(world)?;
    let exit = world.surfaces.iter().copied().find_map(|candidate| {
        if candidate.id.edge != Edge::Top || candidate.id.window.is_none_or(|id| id == source) {
            return None;
        }
        let site = DoorSite::new(candidate, (candidate.start + candidate.end) * 0.5);
        let (_, to) = site.resolve(world)?;
        let delta = to - from;
        (delta.x.hypot(delta.y) > 1.8 * height).then_some(site)
    })?;
    Some(Portal {
        entry,
        exit,
        elapsed: 0.0,
        returning: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rain_runs_straight_only_between_umbrella_opening_and_glance() {
        assert_eq!(rain_distance(RAIN_RUN), 0.0);
        assert_eq!(rain_distance(RAIN_STOP), RAIN_TRAVEL);
        assert_eq!(rain_distance(RAIN_END), RAIN_TRAVEL);
        assert!(rain_distance(1.5) < rain_distance(1.9));
        assert_eq!(rain_cue(2.0, -1.0).offset, -rain_cue(2.0, 1.0).offset);
    }

    #[test]
    fn door_has_a_clear_frame_on_both_sides_of_the_transfer() {
        assert!(door_cue(0.0).visible);
        assert!(door_cue(1.4).visible);
        assert!(!door_cue(1.60).visible);
        assert!(door_cue(2.0).art.is_some());
        for elapsed in [DOOR_TRANSFER - 0.1, DOOR_TRANSFER, DOOR_TRANSFER + 0.1] {
            let cue = door_cue(elapsed);
            assert!(!cue.visible && cue.art.is_none());
        }
        assert!(!door_cue(DOOR_EXIT + 0.2).visible);
        assert!(door_cue(DOOR_EXIT + 0.4).visible);
    }
}
