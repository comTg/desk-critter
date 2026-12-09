use crate::animation::{
    Action, Animator, Clip, Interpolation, Joint, MAX_JOINTS, MAX_LOOK_JOINTS, Node, Property, Rig,
    Track, Transform,
};
use crate::behavior::{
    Body, CLIMB_TOP_SAMPLES, ClimbTop, Critter, DEFAULT_CLIMB_SPEED, DEFAULT_WALK_SPEED,
    MAX_FIDGETS, REST_YAW, Reaction, Ride, Slumber,
};
use crate::motion::{PET_HEIGHT, Point};
use crate::prop::{PropKind, PropMotion, PropPhase, Sweep};
use crate::scene;
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Quat, Vec2, Vec3, Vec4};
use gltf::{animation, buffer, mesh};
use serde::Deserialize;
use std::{collections::BTreeMap, error::Error, fs, io, ops::Range, path::Path};

const STATES: [&str; 7] = ["idle", "walk", "climb", "fall", "land", "dangle", "sit"];
const SCENE_STATES: [&str; 4] = ["rain", "door-enter", "door-exit", "butterfly"];
const OPTIONAL_STATES: [&str; 19] = [
    "climb-top",
    "lie",
    "think",
    "poke",
    "peek",
    "ride",
    "stretch",
    "hesitate",
    "startle",
    "nuzzle",
    "tickle",
    "dizzy",
    "sleep-lie",
    "sleep-sit",
    "wake-lie",
    "wake-sit",
    "hang",
    "wave",
    "bump",
];
/// Seconds a fidget clip may last.
const FIDGET_SECONDS: std::ops::RangeInclusive<f64> = 0.8..=3.0;
/// One-shot states, as opposed to loops, when the demo plays every mapping in turn.
const ONE_SHOTS: [&str; 20] = [
    "land",
    "sit",
    "climb-top",
    "lie",
    "think",
    "poke",
    "peek",
    "ride",
    "stretch",
    "hesitate",
    "fidget",
    "startle",
    "nuzzle",
    "tickle",
    "dizzy",
    "wake-lie",
    "wake-sit",
    "hang",
    "wave",
    "bump",
];
/// How much wider than its hit capsule the head counts as being touched by a stroke.
const HEAD_SLACK: f32 = 1.5;
/// Points below the support that still count as resting on it, for skin crossing the plane.
const DIP_TOLERANCE: f32 = 1.0;
const PROP_PREFIX: &str = "prop:";

type LoadResult<T> = Result<T, Box<dyn Error>>;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub color: [f32; 3],
    pub joints: [u16; 4],
    pub weights: [f32; 4],
}

struct Capsule {
    joint: usize,
    bottom: Vec3,
    top: Vec3,
    radius: f32,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct PetConfig {
    height_points: f32,
    walk_speed: f64,
    climb_speed: f64,
    #[serde(default)]
    grip_joints: Vec<String>,
    walk_yaw_degrees: Option<f32>,
    #[serde(default)]
    matcap_fill: f32,
    foot_origin: [f32; 3],
    climb_top_root: Option<String>,
    /// Where the ride clip holds its braced pose while the window keeps moving.
    ride_hold_seconds: Option<f64>,
    animations: BTreeMap<String, String>,
    hit_capsules: Vec<CapsuleConfig>,
    cola: Option<PropConfig>,
    #[serde(default)]
    props: BTreeMap<String, PropConfig>,
    /// Short clips to play now and then over a settled idle; none when left out.
    #[serde(default)]
    fidgets: Vec<String>,
    /// The fidgets that look sleepy, played more often late at night.
    #[serde(default)]
    sleepy_fidgets: Vec<String>,
    /// The joint whose hit capsules are the head, for strokes and effects over it.
    head_joint: Option<String>,
    /// Joints that turn toward the cursor, from the root outward along one chain.
    #[serde(default)]
    look_joints: Vec<LookConfig>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LookConfig {
    joint: String,
    /// This joint's part of the whole turn; the parts add up to at most one.
    share: f32,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct PropConfig {
    material: String,
    visible_from: f64,
    visible_until: f64,
}

struct Prop {
    clip: usize,
    visible: Range<f64>,
    indices: Range<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CapsuleConfig {
    joint: String,
    from: [f32; 3],
    to: [f32; 3],
    radius: f32,
}

pub struct Pet {
    pub rig: Rig,
    pub origin: Vec3,
    pub points_per_unit: f32,
    pub height_points: f32,
    pub body: Body,
    pub walk_yaw: f32,
    pub matcap_fill: f32,
    pub shadow_half_width: f32,
    /// The skin joint of the head's hit capsules.
    head: Option<usize>,
    actions: Option<Vec<(&'static str, usize)>>,
    fidget_clips: Vec<usize>,
    capsules: Vec<Capsule>,
    body_index_count: u32,
    props: [Option<Prop>; PropKind::COUNT],
}

pub struct Asset {
    pub pet: Pet,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
}

impl Asset {
    pub fn load(path: Option<&Path>) -> LoadResult<Self> {
        if let Some(path) = path {
            let bytes = fs::read(path)?;
            let config = match fs::read_to_string(path.with_file_name("pet.toml")) {
                Ok(text) => Some(toml::from_str(&text)?),
                Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                Err(error) => return Err(error.into()),
            };
            Self::from_glb(&bytes, config)
        } else {
            Self::from_glb(
                include_bytes!("../assets/pets/naiwa/model.glb"),
                Some(toml::from_str(include_str!(
                    "../assets/pets/naiwa/pet.toml"
                ))?),
            )
        }
    }

    #[cfg(test)]
    pub(crate) fn load_bundled_body() -> LoadResult<Self> {
        let mut config: PetConfig = toml::from_str(include_str!("../assets/pets/naiwa/pet.toml"))?;
        config.cola = None;
        config.props.clear();
        Self::from_glb(
            include_bytes!("../assets/pets/naiwa/model.glb"),
            Some(config),
        )
    }

    fn from_glb(bytes: &[u8], mut config: Option<PetConfig>) -> LoadResult<Self> {
        let asset = gltf::Gltf::from_slice(bytes)?;
        let blob = asset
            .blob
            .as_deref()
            .ok_or("expected a binary GLB buffer")?;
        for buffer in asset.buffers() {
            if buffer.index() != 0
                || !matches!(buffer.source(), buffer::Source::Bin)
                || buffer.length() > blob.len()
            {
                return Err("GLB must contain its complete mesh and animation buffers".into());
            }
        }
        let data = |_: gltf::Buffer<'_>| Some(blob);
        let scene = asset
            .default_scene()
            .or_else(|| asset.scenes().next())
            .ok_or("GLB has no scene")?;
        let mut stack: Vec<_> = scene.nodes().map(|node| (node, None)).collect();
        let mut remap = vec![None; asset.nodes().len()];
        let mut nodes = Vec::new();
        let mut skinned_mesh = None;

        while let Some((node, parent)) = stack.pop() {
            let index = nodes.len();
            if remap[node.index()].replace(index).is_some() {
                return Err("GLB scene contains a repeated node".into());
            }
            let (translation, rotation, scale) = node.transform().decomposed();
            let rotation = Quat::from_array(rotation);
            let translation = Vec3::from_array(translation);
            let scale = Vec3::from_array(scale);
            if !translation.is_finite() || !unit_candidate(rotation.into()) || !scale.is_finite() {
                return Err("GLB node has an invalid transform".into());
            }
            nodes.push(Node {
                parent,
                bind: Transform {
                    translation,
                    rotation: rotation.normalize(),
                    scale,
                },
            });
            stack.extend(node.children().map(|child| (child, Some(index))));
            if let (Some(mesh), Some(skin)) = (node.mesh(), node.skin())
                && skinned_mesh.replace((mesh, skin)).is_some()
            {
                return Err("GLB scene must have one skinned mesh".into());
            }
        }
        let (mesh, skin) = skinned_mesh.ok_or("GLB scene has no skinned mesh")?;

        let joint_count = skin.joints().len();
        if !(1..=MAX_JOINTS).contains(&joint_count) {
            return Err(format!("GLB skin must have 1 to {MAX_JOINTS} joints").into());
        }
        let inverse_bind = match skin.reader(data).read_inverse_bind_matrices() {
            Some(values) => values
                .map(|matrix| Mat4::from_cols_array_2d(&matrix))
                .collect(),
            None => vec![Mat4::IDENTITY; joint_count],
        };
        if inverse_bind.len() != joint_count
            || inverse_bind.iter().any(|matrix| !matrix.is_finite())
        {
            return Err("GLB has invalid inverse bind matrices".into());
        }
        let joints = skin
            .joints()
            .zip(inverse_bind)
            .map(|(node, inverse_bind)| {
                Ok(Joint {
                    node: remap[node.index()].ok_or("GLB skin joint lies outside its scene")?,
                    inverse_bind,
                })
            })
            .collect::<LoadResult<Vec<_>>>()?;

        let mut vertices = Vec::new();
        let mut indices = Vec::new();
        for primitive in mesh.primitives().filter(|primitive| {
            !primitive
                .material()
                .name()
                .is_some_and(|name| name.starts_with(PROP_PREFIX))
        }) {
            append_primitive(primitive, blob, joint_count, &mut vertices, &mut indices)?;
        }
        let body_index_count = u32::try_from(indices.len())?;
        let bounds = Bounds::of(vertices.iter().map(|vertex| Vec3::from(vertex.position)))
            .ok_or("GLB mesh has no vertices")?;
        let height = bounds.max.y - bounds.min.y;
        if height <= 0.0 || !height.is_finite() {
            return Err("GLB mesh has an invalid height".into());
        }
        let mut clips = Vec::new();
        for anim in asset.animations() {
            let mut tracks = Vec::new();
            for channel in anim.channels() {
                if let Some(node) = remap[channel.target().node().index()]
                    && let Some(track) = read_track(channel, node, blob)?
                {
                    tracks.push(track);
                }
            }
            if !tracks.is_empty() {
                let duration = tracks
                    .iter()
                    .map(|track| track.times[track.times.len() - 1])
                    .fold(0.0, f32::max);
                let name = anim
                    .name()
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("animation-{}", anim.index() + 1));
                clips.push(Clip {
                    name,
                    tracks,
                    duration,
                });
            }
        }
        if clips.is_empty() {
            return Err("GLB has no transform animation for its scene".into());
        }
        let walk_yaw = match config.as_ref().and_then(|pet| pet.walk_yaw_degrees) {
            Some(degrees) if (0.0..=90.0).contains(&degrees) => degrees.to_radians(),
            Some(_) => return Err("pet.toml walk-yaw-degrees must be between 0 and 90".into()),
            None => REST_YAW,
        };
        let matcap_fill = config.as_ref().map_or(0.0, |config| config.matcap_fill);
        if !(0.0..=1.0).contains(&matcap_fill) {
            return Err("pet.toml matcap-fill must be between 0 and 1".into());
        }
        let joint_index = |name: &str| {
            skin.joints()
                .position(|node| node.name() == Some(name))
                .ok_or_else(|| format!("pet.toml references missing joint {name}"))
        };
        let head = config
            .as_ref()
            .and_then(|config| config.head_joint.as_deref())
            .map(joint_index)
            .transpose()?;
        let mut look = Vec::new();
        if let Some(config) = &config {
            if config.look_joints.len() > MAX_LOOK_JOINTS {
                return Err(
                    format!("pet.toml lists more than {MAX_LOOK_JOINTS} look joints").into(),
                );
            }
            let mut reached = 0.0;
            for entry in &config.look_joints {
                let node = joints[joint_index(&entry.joint)?].node;
                reached += entry.share;
                if !(entry.share > 0.0 && reached <= 1.0 + 1e-4) {
                    return Err(
                        "pet.toml look-joints shares must be positive and add up to at most 1"
                            .into(),
                    );
                }
                let descends = look.last().is_none_or(|&(previous, _)| {
                    let mut parent = nodes[node].parent;
                    while let Some(index) = parent {
                        if index == previous {
                            return true;
                        }
                        parent = nodes[index].parent;
                    }
                    false
                });
                if !descends {
                    return Err("pet.toml look-joints must run down one chain from the root".into());
                }
                look.push((node, reached.min(1.0)));
            }
        }
        let mut prop_configs = [const { None }; PropKind::COUNT];
        let mut scene_actions = Vec::new();
        let fidget_names = config
            .as_mut()
            .map(|config| std::mem::take(&mut config.fidgets))
            .unwrap_or_default();
        if fidget_names.len() > MAX_FIDGETS {
            return Err(format!("pet.toml lists more than {MAX_FIDGETS} fidgets").into());
        }
        let mut sleepy = [false; MAX_FIDGETS];
        for name in config
            .as_mut()
            .map(|config| std::mem::take(&mut config.sleepy_fidgets))
            .unwrap_or_default()
        {
            let slot = fidget_names
                .iter()
                .position(|fidget| *fidget == name)
                .ok_or_else(|| {
                    format!("pet.toml sleepy fidget {name} is not one of the fidgets")
                })?;
            sleepy[slot] = true;
        }
        if let Some(config) = &mut config {
            for state in SCENE_STATES {
                if let Some(name) = config.animations.remove(state)
                    && let Some(clip) = clips.iter().position(|clip| clip.name == name)
                {
                    scene_actions.push((state, clip));
                }
            }
            for kind in PropKind::ALL {
                let mapping = config.props.remove(kind.name()).or_else(|| {
                    if kind == PropKind::Cola {
                        config.cola.take()
                    } else {
                        None
                    }
                });
                prop_configs[kind as usize] = mapping.zip(config.animations.remove(kind.name()));
            }
            if !config.props.is_empty() {
                return Err("pet.toml has an unknown prop".into());
            }
        }
        let mut climb_top = None;
        let ride_hold = config.as_ref().and_then(|config| config.ride_hold_seconds);
        let (origin, height_points, speeds, grip, capsules, actions) = if let Some(config) = config
        {
            let origin = Vec3::from(config.foot_origin);
            let speeds = (config.walk_speed, config.climb_speed);
            let positive = |value: f64| value.is_finite() && value > 0.0;
            if !origin.is_finite()
                || !positive(f64::from(config.height_points))
                || !positive(speeds.0)
                || !positive(speeds.1)
            {
                return Err("pet.toml has an invalid origin, height, walk or climb speed".into());
            }
            let grip = config
                .grip_joints
                .iter()
                .map(|name| joint_index(name))
                .collect::<Result<Vec<_>, _>>()?;
            match (config.animations.get("climb-top"), config.climb_top_root) {
                (Some(name), Some(root)) => {
                    let clip = clips
                        .iter()
                        .position(|clip| clip.name == *name)
                        .ok_or("pet.toml has no GLB clip for climb-top")?;
                    let node = asset
                        .nodes()
                        .find(|node| node.name() == Some(root.as_str()))
                        .and_then(|node| remap[node.index()])
                        .ok_or("pet.toml climb-top-root is missing from the scene")?;
                    climb_top = Some(take_climb_top(&mut clips[clip], &nodes, node)?);
                }
                (None, None) => {}
                _ => return Err("climb-top requires both an animation and a root node".into()),
            }
            let mut actions = Vec::with_capacity(config.animations.len());
            for state in STATES.into_iter().chain(
                OPTIONAL_STATES
                    .into_iter()
                    .filter(|state| config.animations.contains_key(*state)),
            ) {
                let clip = config
                    .animations
                    .get(state)
                    .and_then(|name| clips.iter().position(|clip| clip.name == *name))
                    .ok_or_else(|| format!("pet.toml has no GLB clip for state {state}"))?;
                actions.push((state, clip));
            }
            if config.animations.len() != actions.len() || config.hit_capsules.is_empty() {
                return Err("pet.toml has an unknown animation state or no hit capsules".into());
            }
            let mut capsules = Vec::with_capacity(config.hit_capsules.len());
            for capsule in config.hit_capsules {
                let joint = joint_index(&capsule.joint)?;
                let bottom = Vec3::from(capsule.from);
                let top = Vec3::from(capsule.to);
                if !bottom.is_finite()
                    || !top.is_finite()
                    || !capsule.radius.is_finite()
                    || capsule.radius <= 0.0
                {
                    return Err(
                        format!("pet.toml has an invalid capsule on {}", capsule.joint).into(),
                    );
                }
                capsules.push(Capsule {
                    joint,
                    bottom,
                    top,
                    radius: capsule.radius,
                });
            }
            (
                origin,
                config.height_points,
                speeds,
                grip,
                capsules,
                Some(actions),
            )
        } else {
            (
                Vec3::new(bounds.center().x, bounds.min.y, bounds.center().z),
                PET_HEIGHT,
                (DEFAULT_WALK_SPEED, DEFAULT_CLIMB_SPEED),
                Vec::new(),
                fit_capsules(&vertices, joint_count),
                None,
            )
        };
        let points_per_unit = height_points / height;
        let diameter = bounds.max - bounds.min;
        let shadow_half_width = diameter.x.max(diameter.z) * points_per_unit * 0.66;
        let rig = Rig {
            nodes,
            joints,
            clips,
            look,
        };
        let clip = |name| state_clip(actions.as_deref(), &rig.clips, name);
        let climb = clip("climb");
        let (front, grip_top) = climb.map_or((0.0, height), |clip| {
            measure_climb(&rig, clip, &vertices, origin, &grip)
        });
        let points = |units: f32| f64::from(units * points_per_unit);
        let duration = |name| {
            clip(name)
                .map(|index| f64::from(rig.clips[index].duration))
                .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
        };
        let lie_seconds = duration("lie");
        let reactions = Reaction::ALL.map(|kind| duration(kind.name()));
        let slumber = |breath, wake| {
            Some(Slumber {
                breath: duration(breath)?,
                wake: duration(wake)?,
            })
        };
        let lie_sleep = slumber("sleep-lie", "wake-lie").filter(|_| lie_seconds.is_some());
        let sit_sleep = slumber("sleep-sit", "wake-sit");
        let sit_seconds = duration("sit").unwrap_or(0.0);
        let poke_seconds = duration("poke");
        let peek_seconds = duration("peek");
        let hesitate_seconds = duration("hesitate");
        let hang_seconds = duration("hang");
        let can_think = clip("think").is_some();
        let ride = match (duration("ride"), ride_hold) {
            (Some(seconds), hold) => {
                let hold = hold.unwrap_or(seconds * 0.5);
                if !(hold > 0.0 && hold < seconds) {
                    return Err("pet.toml ride-hold-seconds must lie inside the ride clip".into());
                }
                Some(Ride { seconds, hold })
            }
            (None, Some(_)) => return Err("pet.toml ride-hold-seconds needs a ride clip".into()),
            (None, None) => None,
        };
        let stretch = clip("stretch")
            .zip(duration("stretch"))
            .map(|(index, seconds)| {
                let (sweep, dip) = measure_prop(
                    &rig,
                    index,
                    &vertices,
                    &[],
                    &(0.0..0.0),
                    origin,
                    points_per_unit,
                );
                PropMotion {
                    seconds,
                    sweep,
                    dip,
                }
            });
        let mut actions = actions;
        let body_vertices = vertices.len();
        let mut props = [const { None }; PropKind::COUNT];
        let mut motions = [None; PropKind::COUNT];
        for (kind, mapping) in PropKind::ALL.into_iter().zip(prop_configs) {
            let Some((config, name)) = mapping else {
                continue;
            };
            let Some(clip) = rig.clips.iter().position(|clip| clip.name == name) else {
                continue;
            };
            let Some(primitive) = mesh.primitives().find(|primitive| {
                config.material.starts_with(PROP_PREFIX)
                    && primitive.material().name() == Some(config.material.as_str())
            }) else {
                continue;
            };
            let seconds = f64::from(rig.clips[clip].duration);
            if !(2.0..=10.0).contains(&seconds) {
                return Err(
                    format!("pet.toml {} clip must last 2 to 10 seconds", kind.name()).into(),
                );
            }
            let visible = config.visible_from..config.visible_until;
            if !(0.0 <= visible.start && visible.start < visible.end && visible.end <= seconds) {
                return Err(format!(
                    "pet.toml has an invalid {} visibility interval",
                    kind.name()
                )
                .into());
            }
            let start = u32::try_from(indices.len())?;
            let vertex_start = vertices.len();
            append_primitive(primitive, blob, joint_count, &mut vertices, &mut indices)?;
            if let Some(actions) = &mut actions {
                actions.push((kind.name(), clip));
            }
            let (sweep, dip) = measure_prop(
                &rig,
                clip,
                &vertices[..body_vertices],
                &vertices[vertex_start..],
                &visible,
                origin,
                points_per_unit,
            );
            props[kind as usize] = Some(Prop {
                clip,
                visible,
                indices: start..u32::try_from(indices.len())?,
            });
            motions[kind as usize] = Some(PropMotion {
                seconds,
                sweep,
                dip,
            });
        }
        let mut fidgets = [None; MAX_FIDGETS];
        let mut fidget_clips = Vec::with_capacity(fidget_names.len());
        for (slot, name) in fidget_names.iter().enumerate() {
            let clip = rig
                .clips
                .iter()
                .position(|clip| clip.name == *name)
                .ok_or_else(|| format!("pet.toml has no GLB clip for fidget {name}"))?;
            let seconds = f64::from(rig.clips[clip].duration);
            if !FIDGET_SECONDS.contains(&seconds) {
                return Err(format!("pet.toml fidget {name} must last 0.8 to 3 seconds").into());
            }
            fidgets[slot] = Some(seconds);
            fidget_clips.push(clip);
            if let Some(actions) = &mut actions {
                actions.push(("fidget", clip));
            }
        }
        if let Some(actions) = &mut actions {
            actions.extend(scene_actions);
        }
        let scene_clip = |name, seconds: f64| {
            state_clip(actions.as_deref(), &rig.clips, name)
                .filter(|&index| (f64::from(rig.clips[index].duration) - seconds).abs() < 0.025)
        };
        let door = scene_clip("door-enter", scene::DOOR_ENTER_END).is_some()
            && scene_clip("door-exit", scene::DOOR_EXIT_LENGTH).is_some();
        let butterfly = scene_clip("butterfly", scene::BUTTERFLY_END).is_some();
        let rain = scene_clip("rain", scene::RAIN_END)
            .zip(props[PropKind::Umbrella as usize].as_ref())
            .filter(|(_, umbrella)| {
                umbrella.visible.start <= scene::RAIN_RUN
                    && umbrella.visible.end >= scene::RAIN_CLEAR
            })
            .is_some();
        Ok(Self {
            pet: Pet {
                rig,
                origin,
                points_per_unit,
                height_points,
                body: Body {
                    walk_speed: speeds.0,
                    climb_speed: speeds.1,
                    wall_gap: points(front),
                    grip_reach: points(grip_top),
                    length: points(diameter.x),
                    climb_top,
                    lie_seconds,
                    sit_seconds,
                    poke_seconds,
                    peek_seconds,
                    props: motions,
                    can_think,
                    walk_yaw,
                    ride,
                    stretch,
                    hesitate_seconds,
                    rain,
                    door,
                    butterfly,
                    hang_seconds,
                    fidgets,
                    sleepy,
                    reactions,
                    lie_sleep,
                    sit_sleep,
                },
                walk_yaw,
                matcap_fill,
                shadow_half_width,
                head,
                actions,
                fidget_clips,
                capsules,
                body_index_count,
                props,
            },
            vertices,
            indices,
        })
    }
}

fn state_clip(actions: Option<&[(&str, usize)]>, clips: &[Clip], name: &str) -> Option<usize> {
    if let Some(actions) = actions {
        actions
            .iter()
            .find(|(state, _)| *state == name)
            .map(|(_, clip)| *clip)
    } else {
        clips.iter().position(|clip| clip.name == name)
    }
}

impl Pet {
    pub fn prop_for_clip(&self, clip: usize) -> Option<PropKind> {
        PropKind::ALL.into_iter().find(|&kind| {
            self.props[kind as usize]
                .as_ref()
                .is_some_and(|prop| prop.clip == clip)
        })
    }

    pub fn draw_ranges(&self, phase: Option<PropPhase>) -> (Range<u32>, Option<Range<u32>>) {
        let body = 0..self.body_index_count;
        let prop = phase.and_then(|phase| {
            self.props[phase.kind as usize]
                .as_ref()
                .filter(|prop| prop.visible.contains(&phase.elapsed))
        });
        match prop {
            Some(prop) if prop.indices.start == body.end => (0..prop.indices.end, None),
            Some(prop) => (body, Some(prop.indices.clone())),
            None => (body, None),
        }
    }

    /// The clip for what the pet is doing: a fidget over its idle, or its state's.
    pub fn critter_action(&self, critter: Critter) -> Action {
        if let Some(fidget) = critter.fidget()
            && let Some(&clip) = self.fidget_clips.get(fidget.index)
        {
            return Action {
                clip,
                repeat: false,
                quick_entry: false,
            };
        }
        let (name, repeat) = critter.state.animation();
        self.action(name, repeat)
    }

    pub fn action(&self, name: &str, repeat: bool) -> Action {
        Action {
            clip: state_clip(self.actions.as_deref(), &self.rig.clips, name).unwrap_or(0),
            repeat,
            quick_entry: name == "poke",
        }
    }

    pub fn demo_len(&self) -> usize {
        self.actions
            .as_ref()
            .map_or(self.rig.clips.len(), |actions| {
                actions
                    .iter()
                    .take_while(|(state, _)| !SCENE_STATES.contains(state))
                    .count()
            })
    }

    pub fn demo_action(&self, step: usize) -> Action {
        if let Some(actions) = &self.actions {
            let (state, clip) = actions[step % self.demo_len()];
            Action {
                clip,
                repeat: !ONE_SHOTS.contains(&state) && self.prop_for_clip(clip).is_none(),
                quick_entry: state == "poke",
            }
        } else {
            let clip = step % self.rig.clips.len();
            let name = self.rig.clips[clip].name.as_str();
            Action {
                clip,
                repeat: !matches!(
                    name,
                    "land"
                        | "lie"
                        | "think"
                        | "poke"
                        | "peek"
                        | "ride"
                        | "stretch"
                        | "hesitate"
                        | "startle"
                        | "nuzzle"
                        | "tickle"
                        | "dizzy"
                        | "wake-lie"
                        | "wake-sit"
                        | "hang"
                        | "wave"
                        | "bump"
                ),
                quick_entry: name == "poke",
            }
        }
    }

    pub fn hits(&self, offset: Point, yaw: f32, palette: &[Mat4]) -> bool {
        self.capsule_hits(offset, yaw, palette, None, 1.0)
    }

    /// Whether a point, from the render center, lies on the head: its capsules made a
    /// little wider, since a stroke over the head need not stay inside the outline.
    pub fn touches_head(&self, offset: Point, yaw: f32, palette: &[Mat4]) -> bool {
        self.head
            .is_some_and(|joint| self.capsule_hits(offset, yaw, palette, Some(joint), HEAD_SLACK))
    }

    /// The top of the head on screen, in body heights from the feet (Y up), for the
    /// effects drawn over it.
    pub fn head_top(&self, palette: &[Mat4], yaw: f32) -> Option<Vec2> {
        let joint = self.head?;
        let capsule = self
            .capsules
            .iter()
            .filter(|capsule| capsule.joint == joint)
            .max_by(|a, b| a.top.y.total_cmp(&b.top.y))?;
        let up = (capsule.top - capsule.bottom).normalize_or_zero() * capsule.radius;
        let point = palette[joint].transform_point3(capsule.top + up) - self.origin;
        let (sin, cos) = yaw.sin_cos();
        Some(
            Vec2::new(cos * point.x + sin * point.z, point.y) * self.points_per_unit
                / self.height_points,
        )
    }

    fn capsule_hits(
        &self,
        offset: Point,
        yaw: f32,
        palette: &[Mat4],
        joint: Option<usize>,
        slack: f32,
    ) -> bool {
        let offset = Vec2::new(offset.x as f32, -offset.y as f32 + self.height_points * 0.5)
            / self.points_per_unit;
        let (sin, cos) = yaw.sin_cos();
        let radius = |capsule: &Capsule| capsule.radius * slack;
        self.capsules
            .iter()
            .filter(|capsule| joint.is_none_or(|joint| capsule.joint == joint))
            .any(|capsule| {
                let skin = palette[capsule.joint];
                let project = |point| {
                    let point = skin.transform_point3(point) - self.origin;
                    Vec2::new(cos * point.x + sin * point.z, point.y)
                };
                let from = project(capsule.bottom);
                let to = project(capsule.top);
                let segment = to - from;
                let progress = (offset - from).dot(segment) / segment.length_squared().max(1e-12);
                let nearest = from + segment * progress.clamp(0.0, 1.0);
                (offset - nearest).length_squared() <= radius(capsule) * radius(capsule)
            })
    }
}

fn take_climb_top(clip: &mut Clip, nodes: &[Node], root: usize) -> LoadResult<ClimbTop> {
    let track = clip
        .tracks
        .iter()
        .position(|track| track.node == root && track.property == Property::Translation)
        .ok_or("climb-top has no root translation")?;
    let track = clip.tracks.remove(track);
    let mut basis = Mat4::IDENTITY;
    let mut parent = nodes[root].parent;
    while let Some(index) = parent {
        basis = nodes[index].bind.matrix() * basis;
        parent = nodes[index].parent;
    }
    let origin = track.sample(0.0).truncate();
    let position = |time| basis.transform_vector3(track.sample(time).truncate() - origin);
    let end = position(clip.duration);
    if (origin - nodes[root].bind.translation).length() > 1e-3
        || clip.duration <= 0.0
        || end.y <= 0.0
        || end.z <= 0.0
    {
        return Err("climb-top root must start at bind and move forward and up".into());
    }
    let mut samples = [(0.0, 0.0); CLIMB_TOP_SAMPLES];
    for (i, sample) in samples.iter_mut().enumerate() {
        let p = position(clip.duration * i as f32 / (CLIMB_TOP_SAMPLES - 1) as f32);
        let x = p.z / end.z;
        let y = p.y / end.y;
        // A corner traversal stays in its vertical plane and between its two supports.
        let range = -1e-4..=1.0001;
        if p.x.abs() > 1e-3 || !range.contains(&x) || !range.contains(&y) {
            return Err("climb-top root leaves its transition bounds".into());
        }
        *sample = (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0));
    }
    Ok(ClimbTop {
        duration: f64::from(clip.duration),
        samples,
    })
}

fn append_primitive(
    primitive: mesh::Primitive<'_>,
    blob: &[u8],
    joint_count: usize,
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u32>,
) -> LoadResult<()> {
    if primitive.mode() != mesh::Mode::Triangles {
        return Err("GLB mesh primitive must contain triangles".into());
    }
    let material = primitive.material();
    if material.alpha_mode() != gltf::material::AlphaMode::Opaque {
        return Err("GLB mesh material must be opaque".into());
    }
    let base_color = Vec4::from(material.pbr_metallic_roughness().base_color_factor()).truncate();
    let reader = primitive.reader(|_| Some(blob));
    let positions = reader.read_positions().ok_or("missing POSITION")?;
    let normals = reader.read_normals().ok_or("missing NORMAL")?;
    let joints = reader.read_joints(0).ok_or("missing JOINTS_0")?.into_u16();
    let weights = reader
        .read_weights(0)
        .ok_or("missing WEIGHTS_0")?
        .into_f32();
    let colors = reader.read_colors(0).map(|colors| colors.into_rgb_f32());
    if reader.read_joints(1).is_some() || reader.read_weights(1).is_some() {
        return Err("GLB supports up to four joint influences per vertex".into());
    }
    let count = positions.len();
    if [
        normals.len(),
        joints.len(),
        weights.len(),
        colors.as_ref().map_or(count, ExactSizeIterator::len),
    ]
    .iter()
    .any(|&length| length != count)
    {
        return Err("GLB vertex attribute counts differ".into());
    }
    let start = u32::try_from(vertices.len())?;
    let count = u32::try_from(count)?;
    start
        .checked_add(count)
        .ok_or("GLB mesh has too many vertices")?;
    let color_values = colors
        .into_iter()
        .flatten()
        .chain(std::iter::repeat([1.0; 3]));
    for ((((position, normal), joints), weights), color) in positions
        .zip(normals)
        .zip(joints)
        .zip(weights)
        .zip(color_values)
    {
        let weight = Vec4::from(weights);
        let sum = weight.element_sum();
        let normal = Vec3::from(normal);
        let color = Vec3::from(color) * base_color;
        if !Vec3::from(position).is_finite()
            || normal.try_normalize().is_none()
            || !color.is_finite()
            || !sum.is_finite()
            || sum <= 0.0
            || weight.min_element() < 0.0
            || joints
                .iter()
                .any(|&joint| usize::from(joint) >= joint_count)
        {
            return Err("GLB contains an invalid vertex".into());
        }
        vertices.push(Vertex {
            position,
            normal: normal.normalize().into(),
            color: color.clamp(Vec3::ZERO, Vec3::ONE).into(),
            joints,
            weights: (weight / sum).into(),
        });
    }
    let start_index = indices.len();
    let source: Box<dyn Iterator<Item = u32>> = match reader.read_indices() {
        Some(values) => Box::new(values.into_u32()),
        None => Box::new(0..count),
    };
    for index in source {
        if index >= count {
            return Err("GLB triangle index is out of range".into());
        }
        indices.push(start + index);
    }
    let added = indices.len() - start_index;
    if added == 0 || !added.is_multiple_of(3) {
        return Err("GLB primitive has incomplete triangles".into());
    }
    Ok(())
}

fn read_track(
    channel: animation::Channel<'_>,
    node: usize,
    blob: &[u8],
) -> LoadResult<Option<Track>> {
    use animation::util::ReadOutputs;
    let interpolation = match channel.sampler().interpolation() {
        animation::Interpolation::Step => Interpolation::Step,
        animation::Interpolation::Linear => Interpolation::Linear,
        animation::Interpolation::CubicSpline => Interpolation::Cubic,
    };
    let reader = channel.reader(|_| Some(blob));
    let extend = |key| Vec3::from_array(key).extend(0.0);
    let (property, mut values): (_, Vec<_>) =
        match reader.read_outputs().ok_or("missing animation data")? {
            ReadOutputs::Translations(keys) => (Property::Translation, keys.map(extend).collect()),
            ReadOutputs::Rotations(keys) => (
                Property::Rotation,
                keys.into_f32().map(Vec4::from).collect(),
            ),
            ReadOutputs::Scales(keys) => (Property::Scale, keys.map(extend).collect()),
            ReadOutputs::MorphTargetWeights(_) => return Ok(None),
        };
    let times: Vec<_> = reader
        .read_inputs()
        .ok_or("missing animation times")?
        .collect();
    let stride = interpolation.values_per_key();
    if times.is_empty()
        || times.len().checked_mul(stride) != Some(values.len())
        || times[0] < 0.0
        || times.iter().any(|time| !time.is_finite())
        || times.windows(2).any(|pair| pair[1] <= pair[0])
        || values.iter().any(|value| !value.is_finite())
    {
        return Err("GLB contains an invalid animation sampler".into());
    }
    if property == Property::Rotation {
        for key in values.iter_mut().skip(stride / 2).step_by(stride) {
            if !unit_candidate(*key) {
                return Err("GLB contains an invalid rotation key".into());
            }
            *key = key.normalize();
        }
    }
    Ok(Some(Track {
        node,
        property,
        interpolation,
        times,
        values,
    }))
}

fn unit_candidate(rotation: Vec4) -> bool {
    let squared = rotation.length_squared();
    squared.is_finite() && squared > f32::MIN_POSITIVE
}

#[derive(Clone, Copy)]
struct Bounds {
    min: Vec3,
    max: Vec3,
}

impl Bounds {
    fn of(points: impl Iterator<Item = Vec3>) -> Option<Self> {
        let mut points = points;
        let first = points.next()?;
        Some(points.fold(
            Self {
                min: first,
                max: first,
            },
            |bounds, point| Self {
                min: bounds.min.min(point),
                max: bounds.max.max(point),
            },
        ))
    }

    fn center(self) -> Vec3 {
        self.min.lerp(self.max, 0.5)
    }
}

/// Times through a clip: each authored key and `per_key - 1` points between neighbors.
fn sample_times(clip: &Clip, per_key: usize) -> Vec<f32> {
    let mut keys: Vec<f32> = clip
        .tracks
        .iter()
        .flat_map(|track| track.times.iter().copied())
        .chain([0.0, clip.duration])
        .collect();
    keys.sort_by(f32::total_cmp);
    keys.dedup();
    let mut times: Vec<f32> = keys
        .windows(2)
        .flat_map(|pair| {
            (0..per_key)
                .map(move |step| pair[0] + (pair[1] - pair[0]) * step as f32 / per_key as f32)
        })
        .collect();
    times.extend(keys.last());
    times
}

fn skinned(palette: &[Mat4; MAX_JOINTS], vertex: &Vertex) -> Vec3 {
    vertex
        .joints
        .iter()
        .zip(vertex.weights)
        .map(|(&joint, weight)| {
            palette[usize::from(joint)].transform_point3(vertex.position.into()) * weight
        })
        .sum()
}

fn dominant_joint(vertex: &Vertex) -> usize {
    usize::from(vertex.joints[Vec4::from(vertex.weights).max_position()])
}

/// Everything a one-shot clip draws, with the prop only while it shows, in points at medium
/// size from the feet; and apart from that, whatever hangs below the support.
fn measure_prop(
    rig: &Rig,
    clip: usize,
    body: &[Vertex],
    prop: &[Vertex],
    visible: &Range<f64>,
    origin: Vec3,
    points_per_unit: f32,
) -> (Sweep, Option<Sweep>) {
    let duration = f64::from(rig.clips[clip].duration);
    let mut animator = Animator::new(
        rig,
        Action {
            clip,
            repeat: false,
            quick_entry: false,
        },
    );
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    let mut dip: Option<(Vec3, Vec3)> = None;
    let steps = (duration * 60.0).ceil().max(1.0) as u32;
    // Include the visibility boundaries even when they lie between sample frames.
    for time in (0..=steps)
        .map(|i| duration * f64::from(i) / f64::from(steps))
        .chain([visible.start, visible.end])
    {
        let pose = animator.sample(rig, time);
        let prop = if time >= visible.start && time <= visible.end {
            prop
        } else {
            &[]
        };
        for vertex in body.iter().chain(prop) {
            let point = (skinned(pose, vertex) - origin) * points_per_unit;
            min = min.min(point);
            max = max.max(point);
            if point.y < -DIP_TOLERANCE {
                let (low, high) = dip.get_or_insert((point, point));
                *low = low.min(point);
                *high = high.max(point);
            }
        }
    }
    // Leave a point of clearance around the sampled sweeps, except at the feet.
    let sweep = |min: Vec3, max: Vec3, floor: f32| Sweep {
        min: (min - Vec3::new(1.0, floor, 1.0)).to_array().map(f64::from),
        max: (max + Vec3::ONE).to_array().map(f64::from),
    };
    (
        sweep(min, max, if min.y < -DIP_TOLERANCE { 1.0 } else { 0.0 }),
        dip.map(|(low, high)| sweep(low, high, 1.0)),
    )
}

fn measure_climb(
    rig: &Rig,
    clip: usize,
    vertices: &[Vertex],
    origin: Vec3,
    grip: &[usize],
) -> (f32, f32) {
    let mut animator = Animator::new(
        rig,
        Action {
            clip,
            repeat: false,
            quick_entry: false,
        },
    );
    let mut front = f32::MIN;
    let mut top = f32::MIN;
    for time in sample_times(&rig.clips[clip], 4) {
        let palette = animator.sample(rig, f64::from(time));
        for vertex in vertices {
            let point = skinned(palette, vertex) - origin;
            front = front.max(point.z);
            if grip.is_empty() || grip.contains(&dominant_joint(vertex)) {
                top = top.max(point.y);
            }
        }
    }
    (front, top)
}

fn fit_capsules(vertices: &[Vertex], joint_count: usize) -> Vec<Capsule> {
    // Preview-only proxies follow the dominant joints. The final pet can carry
    // authored capsules suited to its silhouettes and exposed limbs.
    let mut points = vec![Vec::new(); joint_count];
    for vertex in vertices {
        let strongest = Vec4::from(vertex.weights).max_position();
        points[usize::from(vertex.joints[strongest])].push(Vec3::from(vertex.position));
    }
    points
        .into_iter()
        .enumerate()
        .filter_map(|(joint, points)| {
            let bounds = Bounds::of(points.into_iter())?;
            let section = bounds.max - bounds.min;
            let radius = section.x.max(section.z) * 0.5;
            let center = bounds.center();
            let half_segment = (section.y * 0.5 - radius).max(0.0);
            Some(Capsule {
                joint,
                bottom: center - Vec3::Y * half_segment,
                top: center + Vec3::Y * half_segment,
                radius,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animation::Animator;

    const PLACEHOLDER: &[u8] = include_bytes!("../assets/pets/placeholder/model.glb");

    #[test]
    fn generated_glb_uses_three_joints_and_plays_all_seven_actions() {
        let pet = Asset::from_glb(PLACEHOLDER, None).unwrap().pet;
        assert_eq!(pet.matcap_fill, 0.0);
        assert_eq!(pet.rig.joints.len(), 3);
        assert_eq!(pet.rig.clips.len(), 7);
        assert!(pet.body.lie_seconds.is_none() && !pet.body.can_think);
        for name in ["idle", "walk", "climb", "fall", "land", "dangle", "sit"] {
            let action = pet.action(name, name != "land");
            assert_eq!(pet.rig.clips[action.clip].name, name);
            let mut animator = Animator::new(&pet.rig, action);
            let start = animator.sample(&pet.rig, 0.0)[2];
            let later = animator.sample(&pet.rig, 0.18)[2];
            assert!(later.is_finite());
            assert!(
                !start.abs_diff_eq(later, 1e-4),
                "{name} must move the tip joint"
            );
            let end = animator.sample(&pet.rig, f64::from(pet.rig.clips[action.clip].duration))[2];
            if action.repeat {
                assert!(start.abs_diff_eq(end, 1e-6), "{name} must loop");
            } else {
                assert!(end.abs_diff_eq(animator.sample(&pet.rig, 5.0)[2], 1e-6));
            }
        }
    }

    fn naiwa_joints<const N: usize>(names: [&str; N]) -> [usize; N] {
        let glb = gltf::Gltf::from_slice(include_bytes!("../assets/pets/naiwa/model.glb")).unwrap();
        let skin = glb.skins().next().unwrap();
        names.map(|name| skin.joints().position(|n| n.name() == Some(name)).unwrap())
    }

    #[test]
    fn naiwa_climbs_with_its_front_at_the_wall_and_its_hands_at_the_top() {
        let Asset { pet, vertices, .. } = Asset::load_bundled_body().unwrap();
        let climb = pet.action("climb", true);
        let hands = naiwa_joints(["hand.L", "hand.R"]);
        let mut animator = Animator::new(&pet.rig, climb);
        let mut grip_top = f32::MIN;
        let mut gaps = Vec::new();
        // Twice as dense as the load-time measurement.
        for time in sample_times(&pet.rig.clips[climb.clip], 8) {
            let palette = *animator.sample(&pet.rig, f64::from(time));
            let mut front = f32::MIN;
            for vertex in &vertices {
                let point = (skinned(&palette, vertex) - pet.origin) * pet.points_per_unit;
                front = front.max(point.z);
                if hands.contains(&dominant_joint(vertex)) {
                    grip_top = grip_top.max(point.y);
                }
            }
            gaps.push(pet.body.wall_gap as f32 - front);
        }
        let (closest, farthest) = gaps.iter().fold((f32::MAX, f32::MIN), |(a, b), &gap| {
            (a.min(gap), b.max(gap))
        });
        println!(
            "wall_gap={:.2} front_to_wall min={closest:.3} max={farthest:.3} grip_reach={:.2} length={:.2}",
            pet.body.wall_gap, pet.body.grip_reach, pet.body.length
        );
        assert!(
            closest >= 0.0,
            "the front reaches past the wall by {closest}"
        );
        assert!(
            farthest <= 1.0,
            "the front stays {farthest} points off the wall"
        );
        assert!((grip_top - pet.body.grip_reach as f32).abs() < 0.05);
        // The hands, not the head, define the reach.
        assert!(pet.body.grip_reach < f64::from(pet.height_points) * 0.95);
        assert!(pet.body.length > pet.body.wall_gap);
    }

    #[test]
    fn naiwa_climb_keeps_each_planted_hand_and_opposite_foot_still() {
        let Asset { pet, vertices, .. } = Asset::load_bundled_body().unwrap();
        let climb = pet.action("climb", true);
        let contact = f64::from(pet.rig.clips[climb.clip].duration) / 2.0;
        let names = ["hand.L", "foot.R", "hand.R", "foot.L"];
        let joints = naiwa_joints(names);
        let mut animator = Animator::new(&pet.rig, climb);
        for ((name, joint), offset) in names
            .into_iter()
            .zip(joints)
            .zip([0.0, 0.0, contact, contact])
        {
            let skin: Vec<_> = vertices
                .iter()
                .filter(|vertex| dominant_joint(vertex) == joint)
                .collect();
            let mut start = Vec2::ZERO;
            let mut slip = 0.0_f32;
            for frame in 0..=80 {
                let dt = contact * f64::from(frame) / 80.0;
                let palette = animator.sample(&pet.rig, offset + dt);
                let point = skin
                    .iter()
                    .map(|vertex| skinned(palette, vertex))
                    .sum::<Vec3>()
                    * (pet.points_per_unit / skin.len() as f32);
                let position = Vec2::new(point.z, point.y + (pet.body.climb_speed * dt) as f32);
                if frame == 0 {
                    start = position;
                }
                slip = slip.max((start - position).length());
            }
            for size in [0.75, 1.0, 1.25] {
                println!(
                    "climb_slip joint={name} size={size} slip={:.3}",
                    slip * size
                );
                assert!(
                    slip * size <= 2.0,
                    "{name} slips across the wall: {}",
                    slip * size
                );
            }
        }
    }

    #[test]
    fn naiwa_top_pose_and_root_traverse_the_corner_in_both_directions() {
        let Asset { pet, vertices, .. } = Asset::load_bundled_body().unwrap();
        let path = pet.body.climb_top.unwrap();
        let action = pet.action("climb-top", false);
        let mut crossing = Animator::new(&pet.rig, action);
        let mut climb = Animator::new(&pet.rig, pet.action("climb", true));
        let base = Point::new(-pet.body.wall_gap, pet.body.grip_reach);
        let top = Point::new(pet.body.length, 0.0);
        let corner_pose = *crossing.sample(&pet.rig, 0.0);
        assert!(
            corner_pose
                .iter()
                .zip(climb.sample(&pet.rig, 0.0))
                .all(|(a, b)| a.abs_diff_eq(*b, 1e-4))
        );
        assert_eq!(path.position(0.0, false, base, top), base);
        assert_eq!(path.position(path.duration, false, base, top), top);
        assert_eq!(path.position(0.0, true, base, top), top);
        assert_eq!(path.position(path.duration, true, base, top), base);
        let standing_pose = *crossing.sample(&pet.rig, path.duration);
        let mut reversed = Animator::new(&pet.rig, action);
        reversed.set_phase(path.duration, -1.0, 0.0);
        assert_eq!(*reversed.sample(&pet.rig, 0.0), standing_pose);
        assert_eq!(*reversed.sample(&pet.rig, path.duration), corner_pose);
        assert_eq!(*reversed.sample(&pet.rig, 5.0), corner_pose);
        let mut intrusion = 0.0_f64;
        for frame in 0..=96 {
            let time = path.duration * f64::from(frame) / 96.0;
            let root = path.position(time, false, base, top);
            let reverse = path.position(path.duration - time, true, base, top);
            assert!((root.x - reverse.x).hypot(root.y - reverse.y) < 1e-8);
            let palette = crossing.sample(&pet.rig, time);
            for vertex in &vertices {
                let p = (skinned(palette, vertex) - pet.origin) * pet.points_per_unit;
                let x_into = root.x + f64::from(p.z);
                let y_into = root.y - f64::from(p.y);
                intrusion = intrusion.max(x_into.min(y_into));
            }
        }
        println!("climb-top penetration={intrusion:.3}pt");
        assert!(
            intrusion <= 1.0,
            "climb-top enters the window by {intrusion:.3} points"
        );
    }

    #[test]
    fn rejects_non_glb_data() {
        assert!(Asset::from_glb(b"not a model", None).is_err());
        assert!(Asset::from_glb(&PLACEHOLDER[..16], None).is_err());
    }

    #[test]
    fn naiwa_keeps_both_arms_against_the_belly_from_idle_through_walk() {
        let pet = Asset::load(None).unwrap().pet;
        let glb = gltf::Gltf::from_slice(include_bytes!("../assets/pets/naiwa/model.glb")).unwrap();
        let skin = glb.skins().next().unwrap();
        let joint = |name: &str| skin.joints().position(|n| n.name() == Some(name)).unwrap();
        let spine = joint("spine");
        let arms = [
            "upper_arm.L",
            "upper_arm.R",
            "forearm.L",
            "forearm.R",
            "hand.L",
            "hand.R",
        ]
        .map(joint);
        let idle = pet.action("idle", true);
        let mut animator = Animator::new(&pet.rig, idle);
        let arm_pose = |palette: &[Mat4; MAX_JOINTS]| {
            let chest_inverse = palette[spine].inverse();
            arms.map(|index| chest_inverse * palette[index])
        };
        let resting = arm_pose(animator.sample(&pet.rig, 0.0));
        for frame in 0..=180 {
            let t = f64::from(frame) / 60.0;
            if frame == 60 {
                animator.select(&pet.rig, pet.action("walk", true), t, None);
            }
            let current = arm_pose(animator.sample(&pet.rig, t));
            assert!(
                current
                    .iter()
                    .zip(resting)
                    .all(|(a, b)| a.abs_diff_eq(b, 1e-4)),
                "arms left their resting pose at {t}s"
            );
        }
    }

    #[test]
    fn naiwa_planted_sole_stays_on_the_ground_as_the_desktop_moves() {
        let Asset { pet, vertices, .. } = Asset::load_bundled_body().unwrap();
        let walk = pet.action("walk", true);
        let (sin, cos) = pet.walk_yaw.sin_cos();
        for scale in [0.75, 1.0, 1.25] {
            let mut animator = Animator::new(&pet.rig, walk);
            animator.set_rate(1.0 / scale, 0.0);
            for (side, phase) in [(1.0, 0.0), (-1.0, 0.5)] {
                let sole: Vec<_> = vertices
                    .iter()
                    .filter(|v| v.position[1] < 0.006 && v.position[0] * side > 0.0)
                    .collect();
                assert!(!sole.is_empty());
                let mut first_x = None;
                // Four samples per authored frame, from touchdown to toe-off.
                for index in 0..=56 {
                    let time = (phase + f64::from(index) / 96.0) * scale;
                    let pose = animator.sample(&pet.rig, time);
                    let mut center = Vec3::ZERO;
                    for v in &sole {
                        for (&joint, &weight) in v.joints.iter().zip(&v.weights) {
                            center += pose[usize::from(joint)].transform_point3(v.position.into())
                                * weight;
                        }
                    }
                    center *= pet.points_per_unit * scale as f32 / sole.len() as f32;
                    let x = cos * center.x + sin * center.z + (pet.body.walk_speed * time) as f32;
                    let planted = *first_x.get_or_insert(x);
                    assert!(
                        (x - planted).abs() < 0.5,
                        "sole drift at {time}s, size {scale}"
                    );
                    assert!(center.y.abs() < 0.5, "sole height at {time}s, size {scale}");
                }
            }
            let before = *animator.sample(&pet.rig, 1.5);
            animator.set_rate(1.0, 1.5);
            let after = animator.sample(&pet.rig, 1.5);
            assert!(
                before
                    .iter()
                    .zip(after)
                    .all(|(a, b)| a.abs_diff_eq(*b, 1e-5))
            );
        }
    }

    #[test]
    fn naiwa_lies_on_its_back_without_sinking_through_the_floor() {
        let Asset { pet, vertices, .. } = Asset::load_bundled_body().unwrap();
        let [spine] = naiwa_joints(["spine"]);
        let lie = pet.action("lie", false);
        let clip = &pet.rig.clips[lie.clip];
        let mut animator = Animator::new(&pet.rig, lie);
        for time in sample_times(clip, 4) {
            let palette = animator.sample(&pet.rig, f64::from(time));
            let floor = vertices
                .iter()
                .map(|vertex| skinned(palette, vertex).y - pet.origin.y)
                .fold(f32::INFINITY, f32::min)
                * pet.points_per_unit;
            assert!(floor.abs() < 1.0, "floor contact at {time}s: {floor}pt");
        }
        let palette = animator.sample(&pet.rig, f64::from(clip.duration));
        let belly = palette[spine].transform_vector3(Vec3::Z).normalize();
        assert!(belly.y > 0.97, "the belly should face up: {belly}");
    }

    #[test]
    fn naiwa_peek_leans_down_with_planted_soles_and_clears_the_perch() {
        let Asset { pet, vertices, .. } = Asset::load_bundled_body().unwrap();
        let [head] = naiwa_joints(["head"]);
        let peek = pet.action("peek", false);
        let duration = pet.body.peek_seconds.unwrap();
        let mut animator = Animator::new(&pet.rig, peek);
        let start = *animator.sample(&pet.rig, 0.0);
        let soles: Vec<_> = vertices
            .iter()
            .filter(|vertex| vertex.position[1] < 0.006)
            .map(|vertex| (vertex, skinned(&start, vertex)))
            .collect();
        assert!(!soles.is_empty());
        let mut slip = 0.0_f32;
        let mut lowest = f32::INFINITY;
        let mut downward = 0.0_f32;
        let mut forward = 0.0_f32;
        let head_tip = Vec3::new(0.0, 1.94, 0.085);
        let starting_tip = start[head].transform_point3(head_tip);
        for time in sample_times(&pet.rig.clips[peek.clip], 8) {
            let pose = animator.sample(&pet.rig, f64::from(time));
            for &(vertex, planted) in &soles {
                slip = slip.max((skinned(pose, vertex) - planted).length());
            }
            lowest = lowest.min(
                vertices
                    .iter()
                    .map(|v| skinned(pose, v).y)
                    .fold(f32::INFINITY, f32::min),
            );
            let tip = pose[head].transform_point3(head_tip);
            downward = downward.max(starting_tip.y - tip.y);
            forward = forward.max(tip.z - starting_tip.z);
        }
        let point_scale = pet.points_per_unit;
        println!(
            "peek duration={duration:.3}s soles={:.3}pt min_y={:.3}pt head_down={:.3}pt head_forward={:.3}pt",
            slip * point_scale,
            lowest * point_scale,
            downward * point_scale,
            forward * point_scale
        );
        assert!(slip * point_scale < 0.5);
        assert!(lowest * point_scale > -0.5);
        assert!(downward * point_scale > 3.0 && forward * point_scale > 3.0);
        assert!(
            start
                .iter()
                .zip(animator.sample(&pet.rig, duration))
                .all(|(a, b)| a.abs_diff_eq(*b, 1e-4))
        );

        let yaw = |from: f32, to: f32, t: f64| {
            from + (to - from).clamp(-10.0 * t as f32, 10.0 * t as f32)
        };
        let path = pet.body.climb_top.unwrap();
        let (mut ingress_overlap, mut egress_overlap) = (0.0_f32, 0.0_f32);
        for side in [-1.0_f32, 1.0] {
            // Window occupies x*side >= 0, y <= 0, with feet one body width in from the corner.
            let offset = pet.body.length as f32 * side;
            let stand = |vertex: Vec3, angle: f32| {
                let x = (Quat::from_rotation_y(angle) * vertex).x * point_scale + offset;
                (x * side).min(-vertex.y * point_scale)
            };
            for phase in [0.0, 0.25, 0.5, 0.75] {
                let mut ingress = Animator::new(&pet.rig, pet.action("walk", true));
                ingress.select(&pet.rig, peek, phase, Some(phase));
                for frame in 0..=24 {
                    let pose = ingress.sample(&pet.rig, phase + f64::from(frame) / 120.0);
                    for vertex in &vertices {
                        ingress_overlap =
                            ingress_overlap.max(stand(skinned(pose, vertex), -side * pet.walk_yaw));
                    }
                }
            }
            let mut egress = Animator::new(&pet.rig, peek);
            let top = pet.action("climb-top", false);
            egress.select(&pet.rig, top, duration, None);
            egress.set_phase(path.duration, 0.0, duration);
            for frame in 0..=36 {
                let dt = f64::from(frame) / 120.0;
                let pose = egress.sample(&pet.rig, duration + dt);
                let angle = yaw(-side * pet.walk_yaw, side * std::f32::consts::FRAC_PI_2, dt);
                for vertex in &vertices {
                    egress_overlap = egress_overlap.max(stand(skinned(pose, vertex), angle));
                }
            }
        }
        println!("peek transition penetration in={ingress_overlap:.3}pt out={egress_overlap:.3}pt");
        assert!(ingress_overlap < 1.0 && egress_overlap < 0.8);
    }

    #[test]
    fn cola_draws_only_with_a_complete_mapping_and_during_its_visible_interval() {
        let bytes = include_bytes!("../assets/pets/naiwa/model.glb");
        let config = || -> PetConfig {
            toml::from_str(include_str!("../assets/pets/naiwa/pet.toml")).unwrap()
        };
        let Asset { pet, indices, .. } = Asset::from_glb(bytes, Some(config())).unwrap();
        let cola = pet.props[PropKind::Cola as usize].as_ref().unwrap();
        let action = pet.action("cola", false);
        assert_eq!(pet.prop_for_clip(action.clip), Some(PropKind::Cola));
        let body = pet.draw_ranges(None).0;
        assert_eq!(body.end, cola.indices.start);
        let phase = |elapsed| {
            Some(PropPhase {
                kind: PropKind::Cola,
                elapsed,
            })
        };
        assert_eq!(pet.draw_ranges(phase(0.0)), (body.clone(), None));
        assert_eq!(
            pet.draw_ranges(phase(cola.visible.start)),
            (0..cola.indices.end, None)
        );
        assert_eq!(
            pet.draw_ranges(phase(cola.visible.end)),
            (body.clone(), None)
        );
        assert_eq!(pet.draw_ranges(phase(f64::NAN)), (body.clone(), None));

        let mut no_clip = config();
        no_clip.animations.remove("cola");
        let mut no_mapping = config();
        no_mapping.cola = None;
        let mut unknown_clip = config();
        unknown_clip
            .animations
            .insert("cola".to_owned(), "missing".to_owned());
        let mut no_mesh = config();
        no_mesh.cola.as_mut().unwrap().material = "prop:missing".to_owned();
        for missing in [no_clip, no_mapping, unknown_clip, no_mesh] {
            let asset = Asset::from_glb(bytes, Some(missing)).unwrap();
            assert!(asset.pet.body.props[PropKind::Cola as usize].is_none());
            assert_eq!(asset.pet.prop_for_clip(cola.clip), None);
            assert_eq!(
                &indices[..body.end as usize],
                &asset.indices[..body.end as usize]
            );
            assert_eq!(asset.pet.points_per_unit, pet.points_per_unit);
            assert_eq!(asset.pet.body.wall_gap, pet.body.wall_gap);
        }
    }

    #[test]
    fn later_prop_draws_do_not_include_earlier_prop_indices() {
        let Asset { pet, indices, .. } = Asset::load(None).unwrap();
        let (body, _) = pet.draw_ranges(None);
        let cola_end = pet.props[PropKind::Cola as usize]
            .as_ref()
            .unwrap()
            .indices
            .end;
        assert!(body.end < cola_end);
        let mut last_end = cola_end;
        for kind in PropKind::ALL.into_iter().skip(1) {
            let Some(prop) = &pet.props[kind as usize] else {
                continue;
            };
            let phase = |elapsed| Some(PropPhase { kind, elapsed });
            assert_eq!(prop.indices.start, last_end);
            assert_eq!(
                pet.draw_ranges(phase(prop.visible.start)),
                (body.clone(), Some(prop.indices.clone()))
            );
            assert_eq!(
                pet.draw_ranges(phase(prop.visible.end)),
                (body.clone(), None)
            );
            last_end = prop.indices.end;
        }
        assert_eq!(last_end as usize, indices.len());
    }

    #[test]
    fn cola_is_rigid_and_feet_remain_planted() {
        let Asset {
            pet,
            vertices,
            indices,
        } = Asset::load(None).unwrap();
        let body = &indices[..pet.body_index_count as usize];
        let range = &pet.props[PropKind::Cola as usize].as_ref().unwrap().indices;
        let can = &indices[range.start as usize..range.end as usize];
        let joint = vertices[can[0] as usize].joints[0];
        assert!(can.iter().all(|&index| {
            let vertex = &vertices[index as usize];
            vertex.joints[0] == joint && vertex.weights == [1.0, 0.0, 0.0, 0.0]
        }));
        let mut animator = Animator::new(&pet.rig, pet.action("cola", false));
        let initial = *animator.sample(&pet.rig, 0.0);
        let soles: Vec<_> = body
            .iter()
            .map(|&index| &vertices[index as usize])
            .filter(|vertex| skinned(&initial, vertex).y < 0.02)
            .collect();
        assert!(!soles.is_empty());
        for i in 1..=120 {
            let time =
                pet.body.props[PropKind::Cola as usize].unwrap().seconds * f64::from(i) / 120.0;
            let pose = animator.sample(&pet.rig, time);
            assert!(soles.iter().all(|vertex| {
                skinned(&initial, vertex).abs_diff_eq(skinned(pose, vertex), 1e-4)
            }));
        }
    }

    #[test]
    fn the_open_umbrella_does_not_add_pointer_hits_outside_the_body() {
        let Asset {
            pet,
            vertices,
            indices,
        } = Asset::load(None).unwrap();
        let umbrella = pet.props[PropKind::Umbrella as usize].as_ref().unwrap();
        let action = pet.action("umbrella", false);
        let mut animator = Animator::new(&pet.rig, action);
        let pose = animator.sample(&pet.rig, 1.9);
        let mut checked = 0;
        for &index in &indices[umbrella.indices.start as usize..umbrella.indices.end as usize] {
            let prop_point =
                (skinned(pose, &vertices[index as usize]) - pet.origin) * pet.points_per_unit;
            if prop_point.y > pet.height_points + 8.0 {
                for yaw in [-crate::behavior::REST_YAW, crate::behavior::REST_YAW] {
                    let (sin, cos) = yaw.sin_cos();
                    let x = cos * prop_point.x + sin * prop_point.z;
                    let y = pet.height_points * 0.5 - prop_point.y;
                    assert!(!pet.hits(Point::new(f64::from(x), f64::from(y)), yaw, pose));
                    checked += 1;
                }
            }
        }
        assert!(
            checked > 20,
            "the umbrella had no sampled canopy above the pet"
        );
    }

    #[test]
    fn bundled_naiwa_meets_asset_budget_and_plays_all_state_mappings() {
        let bytes = include_bytes!("../assets/pets/naiwa/model.glb");
        assert!(bytes.len() <= 2_000_000);
        let Asset { pet, indices, .. } = Asset::load(None).unwrap();
        assert!(indices.len() / 3 <= 12_000);
        assert!((4..=MAX_JOINTS).contains(&pet.rig.joints.len()));
        assert_eq!(
            pet.rig.clips.len(),
            STATES.len()
                + OPTIONAL_STATES.len()
                + SCENE_STATES.len()
                + pet.props.iter().flatten().count()
                + pet.fidget_clips.len()
        );
        assert!(pet.body.rain && pet.body.door);
        assert!(pet.body.butterfly);
        for (state, seconds) in SCENE_STATES.into_iter().zip([
            scene::RAIN_END,
            scene::DOOR_ENTER_END,
            scene::DOOR_EXIT_LENGTH,
            scene::BUTTERFLY_END,
        ]) {
            let action = pet.action(state, false);
            let clip = &pet.rig.clips[action.clip];
            assert_eq!(clip.name, state);
            assert!((f64::from(clip.duration) - seconds).abs() < 0.001);
        }
        assert!(pet.props.iter().all(Option::is_some));
        assert_eq!(pet.origin, Vec3::ZERO);
        assert_ne!(pet.body.walk_speed, DEFAULT_WALK_SPEED);
        assert_ne!(pet.body.climb_speed, DEFAULT_CLIMB_SPEED);
        assert!(pet.matcap_fill > 0.0);

        assert!(pet.body.lie_seconds.is_some() && pet.body.can_think);
        for (index, state) in STATES
            .into_iter()
            .chain(OPTIONAL_STATES)
            .chain(
                PropKind::ALL
                    .into_iter()
                    .filter(|kind| pet.props[*kind as usize].is_some())
                    .map(PropKind::name),
            )
            .enumerate()
        {
            let action = pet.demo_action(index);
            assert_eq!(pet.rig.clips[action.clip].name, state);
            assert!(pet.action(state, action.repeat) == action);
            assert_eq!(action.quick_entry, state == "poke");
            let duration = f64::from(pet.rig.clips[action.clip].duration);
            let mut animator = Animator::new(
                &pet.rig,
                Action {
                    repeat: false,
                    ..action
                },
            );
            let start = *animator.sample(&pet.rig, 0.0);
            let middle = *animator.sample(&pet.rig, duration * 0.37);
            let end = *animator.sample(&pet.rig, duration);
            assert!(middle.iter().all(Mat4::is_finite));
            assert!(
                start
                    .iter()
                    .zip(middle)
                    .any(|(a, b)| !a.abs_diff_eq(b, 1e-4)),
                "{state}"
            );
            if action.repeat {
                assert!(
                    start.iter().zip(end).all(|(a, b)| a.abs_diff_eq(b, 1e-4)),
                    "{state}"
                );
            }
            if state == "idle" {
                assert!(pet.hits(Point::default(), 0.25, &start));
                assert!(!pet.hits(Point::new(130.0, 0.0), 0.25, &start));
            }
        }
    }

    #[test]
    fn naiwa_shows_leave_time_to_see_the_action() {
        let pet = Asset::load(None).unwrap().pet;
        for kind in PropKind::ALL {
            let seconds = pet.body.props[kind as usize].unwrap().seconds;
            let prop = pet.props[kind as usize].as_ref().unwrap();
            // The M22 shows run longer: bubbles about 8 seconds, sunbathing about 10.
            let range = match kind {
                PropKind::Bubbles => 7.5..=8.5,
                PropKind::JumpRope => 7.0..=8.0,
                PropKind::Sunbathe => 9.5..=10.0,
                _ => 6.0..=8.0,
            };
            assert!(range.contains(&seconds), "{}", kind.name());
            assert!((0.25..=0.4).contains(&prop.visible.start));
            // Sunbathing takes the glasses off, then stretches.
            let after = if kind == PropKind::Sunbathe {
                1.0..=1.5
            } else {
                0.25..=0.4
            };
            assert!(
                after.contains(&(seconds - prop.visible.end)),
                "{}",
                kind.name()
            );
        }
        let ride = pet.body.ride.unwrap();
        assert_eq!(ride.hold, 0.5);
        // The window has to stop first; the wobble, look down and belly pats come after.
        assert!((3.0..=3.2).contains(&(ride.seconds - ride.hold)));
        assert!((5.5..=5.7).contains(&pet.body.stretch.unwrap().seconds));
        assert!((1.6..1.8).contains(&pet.body.hesitate_seconds.unwrap()));
    }

    // M20: idle fidgets.

    /// The widest sideways travel of a sole point while it stays on the floor, and the
    /// lowest point of the body, in points. A sole may travel once it has lifted off.
    fn planted_slip(pet: &Pet, vertices: &[Vertex], action: Action) -> (f32, f32) {
        planted_slip_from(pet, vertices, action, 0.0)
    }

    /// The same, from `from` seconds into the clip on.
    fn planted_slip_from(pet: &Pet, vertices: &[Vertex], action: Action, from: f32) -> (f32, f32) {
        let mut animator = Animator::new(&pet.rig, action);
        let soles: Vec<_> = vertices
            .iter()
            .filter(|vertex| vertex.position[1] < 0.006)
            .collect();
        let contact = 0.5 / pet.points_per_unit;
        let mut anchors = vec![None; soles.len()];
        let (mut slip, mut lowest) = (0.0_f32, f32::INFINITY);
        for time in sample_times(&pet.rig.clips[action.clip], 8) {
            if time < from {
                continue;
            }
            let pose = animator.sample(&pet.rig, f64::from(time));
            for (anchor, vertex) in anchors.iter_mut().zip(&soles) {
                let point = skinned(pose, vertex);
                if point.y <= contact {
                    let moved = point - *anchor.get_or_insert(point);
                    slip = slip.max(Vec2::new(moved.x, moved.z).length());
                } else {
                    *anchor = None;
                }
            }
            lowest = lowest.min(
                vertices
                    .iter()
                    .map(|vertex| skinned(pose, vertex).y)
                    .fold(f32::INFINITY, f32::min),
            );
        }
        (slip * pet.points_per_unit, lowest * pet.points_per_unit)
    }

    #[test]
    fn naiwa_fidgets_start_and_end_on_idle_with_planted_soles() {
        let Asset { pet, vertices, .. } = Asset::load_bundled_body().unwrap();
        let idle = *Animator::new(&pet.rig, pet.action("idle", true)).sample(&pet.rig, 0.0);
        assert_eq!(pet.fidget_clips.len(), 8);
        for (index, &clip) in pet.fidget_clips.iter().enumerate() {
            let name = &pet.rig.clips[clip].name;
            let seconds = pet.body.fidgets[index].unwrap();
            assert!((1.0..=2.5).contains(&seconds), "{name} {seconds}");
            let action = Action {
                clip,
                repeat: false,
                quick_entry: false,
            };
            let mut animator = Animator::new(&pet.rig, action);
            assert!(same_body(animator.sample(&pet.rig, 0.0), &idle), "{name}");
            assert!(
                same_body(animator.sample(&pet.rig, seconds), &idle),
                "{name}"
            );
            assert!(
                !same_body(animator.sample(&pet.rig, seconds * 0.5), &idle),
                "{name}"
            );
            let (slip, lowest) = planted_slip(&pet, &vertices, action);
            println!(
                "{name}: {seconds:.2}s, planted soles slip {slip:.3}pt, lowest {lowest:+.3}pt"
            );
            assert!(slip < 0.5 && lowest > -0.5, "{name}");
        }
    }

    // M21: reactions to the user, sleeping and waking.

    fn pose_of(pet: &Pet, name: &str, repeat: bool, time: f64) -> [Mat4; MAX_JOINTS] {
        let mut animator = Animator::new(&pet.rig, pet.action(name, repeat));
        *animator.sample(&pet.rig, time)
    }

    fn lowest_point(pet: &Pet, vertices: &[Vertex], name: &str) -> f32 {
        let action = pet.action(name, false);
        let mut animator = Animator::new(&pet.rig, action);
        sample_times(&pet.rig.clips[action.clip], 4)
            .into_iter()
            .map(|time| {
                let pose = animator.sample(&pet.rig, f64::from(time));
                vertices
                    .iter()
                    .map(|vertex| skinned(pose, vertex).y)
                    .fold(f32::INFINITY, f32::min)
            })
            .fold(f32::INFINITY, f32::min)
            * pet.points_per_unit
    }

    #[test]
    fn naiwa_reactions_start_and_end_on_idle_and_keep_off_the_floor() {
        let Asset { pet, vertices, .. } = Asset::load_bundled_body().unwrap();
        let idle = pose_of(&pet, "idle", true, 0.0);
        for (kind, range) in Reaction::ALL
            .into_iter()
            .zip([1.0..1.4, 2.8..3.2, 3.3..3.7, 2.3..2.7])
        {
            let name = kind.name();
            let seconds = pet.body.reactions[kind as usize].unwrap();
            assert!(range.contains(&seconds), "{name} {seconds}");
            assert!(same_body(&pose_of(&pet, name, false, 0.0), &idle), "{name}");
            assert!(
                same_body(&pose_of(&pet, name, false, seconds), &idle),
                "{name}"
            );
            assert!(
                !same_body(&pose_of(&pet, name, false, seconds * 0.4), &idle),
                "{name}"
            );
            let lowest = lowest_point(&pet, &vertices, name);
            assert!(lowest > -0.5, "{name} {lowest}");
            if kind != Reaction::Tickle {
                // A roll on the back carries the feet; everything else keeps them planted.
                let (slip, _) = planted_slip(&pet, &vertices, pet.action(name, false));
                assert!(slip < 0.5, "{name} {slip}");
            }
            println!("{name}: {seconds:.2}s, lowest {lowest:+.3}pt");
        }
        // The startle is level again early, so the app can turn the head after the cursor.
        let startle = pose_of(&pet, "startle", false, 0.36);
        let head = pet.head.unwrap();
        let tilt = |pose: &[Mat4; MAX_JOINTS]| {
            let (_, rotation, _) = pose[head].to_scale_rotation_translation();
            (rotation * Vec3::Z).y.abs()
        };
        assert!(tilt(&startle) < 0.1);
    }

    #[test]
    fn naiwa_sleeps_and_wakes_from_where_it_lies_or_sits() {
        let Asset { pet, vertices, .. } = Asset::load_bundled_body().unwrap();
        let lie = pet.body.lie_seconds.unwrap();
        let lying = pose_of(&pet, "lie", false, lie);
        let seated = pose_of(&pet, "sit", false, pet.body.sit_seconds);
        let lie_sleep = pet.body.lie_sleep.unwrap();
        let sit_sleep = pet.body.sit_sleep.unwrap();
        assert!((3.0..3.5).contains(&lie_sleep.breath) && (2.8..3.2).contains(&sit_sleep.breath));
        assert!((1.4..1.8).contains(&lie_sleep.wake) && (1.2..1.6).contains(&sit_sleep.wake));
        // Breathing loops on the pose it lay down to, and waking comes back to it.
        for (name, at) in [
            ("sleep-lie", 0.0),
            ("sleep-lie", lie_sleep.breath),
            ("wake-lie", 0.0),
        ] {
            assert!(
                same_body(&pose_of(&pet, name, false, at), &lying),
                "{name} {at}"
            );
        }
        assert!(same_body(
            &pose_of(&pet, "wake-lie", false, lie_sleep.wake),
            &lying
        ));
        assert!(!same_body(&pose_of(&pet, "sleep-lie", false, 1.4), &lying));
        // Asleep sitting, the head droops; waking lifts it back to the seated pose.
        let drooped = pose_of(&pet, "sleep-sit", false, 0.0);
        assert!(!same_body(&drooped, &seated));
        assert!(same_body(
            &pose_of(&pet, "sleep-sit", false, sit_sleep.breath),
            &drooped
        ));
        assert!(same_body(&pose_of(&pet, "wake-sit", false, 0.0), &drooped));
        assert!(same_body(
            &pose_of(&pet, "wake-sit", false, sit_sleep.wake),
            &seated
        ));
        for name in ["sleep-lie", "sleep-sit", "wake-lie", "wake-sit"] {
            let lowest = lowest_point(&pet, &vertices, name);
            assert!(lowest > -0.5, "{name} {lowest}");
        }
        // The loops play as loops in the demo; the rest play once.
        assert!(pet.action("sleep-lie", true).repeat && !pet.demo_action(23).repeat);
    }

    #[test]
    fn the_head_is_found_for_petting_and_for_the_effects_over_it() {
        let pet = Asset::load(None).unwrap().pet;
        let idle = pose_of(&pet, "idle", true, 0.0);
        let half = f64::from(pet.height_points) * 0.5;
        // The middle of the head, the belly, and well beside the head.
        assert!(pet.touches_head(Point::new(0.0, half - 118.0), 0.0, &idle));
        assert!(!pet.touches_head(Point::new(0.0, half - 60.0), 0.0, &idle));
        assert!(!pet.touches_head(Point::new(45.0, half - 118.0), 0.0, &idle));
        let top = pet.head_top(&idle, 0.0).unwrap();
        assert!(top.x.abs() < 0.05 && (0.95..1.05).contains(&top.y), "{top}");
        let lying = pose_of(&pet, "lie", false, pet.body.lie_seconds.unwrap());
        let low = pet.head_top(&lying, 1.0).unwrap();
        assert!(low.y < 0.5 && low.x < -0.2, "{low}");
        // The chest and the head share the turn toward the cursor, the head taking it all.
        let look = &pet.rig.look;
        assert_eq!(look.len(), 2);
        assert!((look[0].1 - 0.35).abs() < 1e-6 && look[1].1 == 1.0);
        assert_eq!(pet.rig.joints[pet.head.unwrap()].node, look[1].0);
    }

    #[test]
    fn look_joints_must_run_down_one_chain_and_share_at_most_the_whole_turn() {
        let bytes = include_bytes!("../assets/pets/naiwa/model.glb");
        let config = |looks: &str| -> PetConfig {
            let text = include_str!("../assets/pets/naiwa/pet.toml").replace(
                r#"look-joints = [{ joint = "spine", share = 0.35 }, { joint = "head", share = 0.65 }]"#,
                looks,
            );
            toml::from_str(&text).unwrap()
        };
        let load = |looks: &str| Asset::from_glb(bytes, Some(config(looks)));
        assert!(load("look-joints = []").unwrap().pet.rig.look.is_empty());
        assert!(load(r#"look-joints = [{ joint = "head", share = 1.0 }]"#).is_ok());
        assert!(load(r#"look-joints = [{ joint = "head", share = 0.5 }, { joint = "spine", share = 0.5 }]"#).is_err());
        assert!(load(r#"look-joints = [{ joint = "spine", share = 0.7 }, { joint = "head", share = 0.7 }]"#).is_err());
        assert!(load(r#"look-joints = [{ joint = "neck", share = 1.0 }]"#).is_err());
        assert!(load(r#"look-joints = [{ joint = "hand.L", share = 0.5 }, { joint = "head", share = 0.5 }]"#).is_err());
    }

    #[test]
    fn fidgets_need_their_clips_and_a_short_length() {
        let bytes = include_bytes!("../assets/pets/naiwa/model.glb");
        let config = || -> PetConfig {
            toml::from_str(include_str!("../assets/pets/naiwa/pet.toml")).unwrap()
        };
        let mut none = config();
        none.fidgets.clear();
        none.sleepy_fidgets.clear();
        let asset = Asset::from_glb(bytes, Some(none)).unwrap();
        assert!(asset.pet.body.fidgets.iter().all(Option::is_none));
        assert!(asset.pet.fidget_clips.is_empty());
        let mut missing = config();
        missing.fidgets.push("juggle".to_owned());
        assert!(Asset::from_glb(bytes, Some(missing)).is_err());
        let mut long = config();
        long.fidgets = vec!["stretch".to_owned()];
        long.sleepy_fidgets.clear();
        assert!(Asset::from_glb(bytes, Some(long)).is_err());
        let mut many = config();
        many.fidgets = vec!["yawn".to_owned(); MAX_FIDGETS + 1];
        assert!(Asset::from_glb(bytes, Some(many)).is_err());
        // Sleepy fidgets must be among the fidgets; Naiwa's are the yawn and rubbing its eyes.
        let mut stranger = config();
        stranger.sleepy_fidgets = vec!["stretch".to_owned()];
        assert!(Asset::from_glb(bytes, Some(stranger)).is_err());
        let pet = Asset::from_glb(bytes, Some(config())).unwrap().pet;
        let sleepy: Vec<_> = (0..MAX_FIDGETS)
            .filter(|&slot| pet.body.sleepy[slot])
            .map(|slot| pet.rig.clips[pet.fidget_clips[slot]].name.as_str())
            .collect();
        assert_eq!(sleepy, ["yawn", "rub-eyes"]);
        let mut awake = config();
        awake.sleepy_fidgets.clear();
        let pet = Asset::from_glb(bytes, Some(awake)).unwrap().pet;
        assert!(pet.body.sleepy.iter().all(|sleepy| !sleepy));
    }

    // M16: the window theater's clips.

    /// Where a joint is in a pose: its skinning matrix applied to its bind position.
    fn joint_point(pet: &Pet, pose: &[Mat4; MAX_JOINTS], joint: usize) -> Vec3 {
        let bind = pet.rig.joints[joint].inverse_bind.inverse();
        pose[joint].transform_point3(bind.transform_point3(Vec3::ZERO))
    }

    fn sole_motion(pet: &Pet, vertices: &[Vertex], name: &str, toes_only: bool) -> (f32, f32) {
        let action = pet.action(name, false);
        let mut animator = Animator::new(&pet.rig, action);
        let start = *animator.sample(&pet.rig, 0.0);
        let mut soles: Vec<_> = vertices
            .iter()
            .filter(|vertex| vertex.position[1] < 0.006)
            .map(|vertex| (vertex, skinned(&start, vertex)))
            .collect();
        if toes_only {
            // The front of each foot: where a stretch stands on its toes.
            let front = |side: f32| {
                soles
                    .iter()
                    .filter(|(_, p)| p.x * side > 0.0)
                    .map(|(_, p)| p.z)
                    .fold(f32::MIN, f32::max)
            };
            let (left, right) = (front(1.0), front(-1.0));
            soles.retain(|(_, p)| p.z >= if p.x > 0.0 { left } else { right } - 0.03);
        }
        assert!(!soles.is_empty());
        let (mut slip, mut lowest) = (0.0_f32, f32::INFINITY);
        for time in sample_times(&pet.rig.clips[action.clip], 8) {
            let pose = animator.sample(&pet.rig, f64::from(time));
            for &(vertex, planted) in &soles {
                let moved = skinned(pose, vertex) - planted;
                slip = slip.max(Vec2::new(moved.x, moved.z).length());
            }
            lowest = lowest.min(
                vertices
                    .iter()
                    .map(|v| skinned(pose, v).y)
                    .fold(f32::INFINITY, f32::min),
            );
        }
        (slip * pet.points_per_unit, lowest * pet.points_per_unit)
    }

    #[test]
    fn naiwa_reactions_keep_their_footing_and_read_at_a_glance() {
        let Asset { pet, vertices, .. } = Asset::load_bundled_body().unwrap();
        let points = pet.points_per_unit;
        let [hips, head, left, right] = naiwa_joints(["hips", "head", "hand.L", "hand.R"]);
        let idle = *Animator::new(&pet.rig, pet.action("idle", true)).sample(&pet.rig, 0.0);
        for name in ["ride", "stretch", "hesitate"] {
            let (slip, lowest) = sole_motion(&pet, &vertices, name, name == "stretch");
            println!("{name}: soles slip {slip:.3}pt, lowest {lowest:.3}pt");
            assert!(slip < 0.5 && lowest > -0.5, "{name}");
            let start = *Animator::new(&pet.rig, pet.action(name, false)).sample(&pet.rig, 0.0);
            assert!(same_body(&start, &idle), "{name}");
        }

        let ride = pet.body.ride.unwrap();
        let mut animator = Animator::new(&pet.rig, pet.action("ride", false));
        let held = *animator.sample(&pet.rig, ride.hold);
        let span = |pose: &[Mat4; MAX_JOINTS]| {
            (joint_point(&pet, pose, left).x - joint_point(&pet, pose, right).x) * points
        };
        println!(
            "ride: hands {:.1}pt apart at rest, {:.1}pt while braced",
            span(&idle),
            span(&held)
        );
        assert!(span(&held) > span(&idle) + 50.0);
        assert!(same_body(animator.sample(&pet.rig, ride.seconds), &idle));

        let stretch = pet.body.stretch.unwrap();
        let mut animator = Animator::new(&pet.rig, pet.action("stretch", false));
        let (mut raised, mut heels) = (0.0_f32, 0.0_f32);
        for time in sample_times(&pet.rig.clips[pet.action("stretch", false).clip], 4) {
            let pose = animator.sample(&pet.rig, f64::from(time));
            raised = raised.max(joint_point(&pet, pose, left).y - joint_point(&pet, &idle, left).y);
            heels = heels.max(
                vertices
                    .iter()
                    .filter(|v| v.position[1] < 0.006 && v.position[2] < 0.0)
                    .map(|v| skinned(pose, v).y)
                    .fold(f32::MIN, f32::max),
            );
        }
        println!(
            "stretch {:.2}s: hands up {:.1}pt, heels up {:.1}pt, needs {:.1}pt overhead",
            stretch.seconds,
            raised * points,
            heels * points,
            stretch.sweep.max[1]
        );
        assert!(raised * points > 45.0 && heels * points > 3.0);
        assert!(stretch.sweep.max[1] < f64::from(pet.height_points) + 20.0);

        let seconds = pet.body.hesitate_seconds.unwrap();
        assert!(seconds < 2.0);
        let mut animator = Animator::new(&pet.rig, pet.action("hesitate", false));
        let last = *animator.sample(&pet.rig, seconds);
        let crouch = (joint_point(&pet, &idle, hips).y - joint_point(&pet, &last, hips).y) * points;
        let look = (last[head].transform_vector3(Vec3::Z).y
            - idle[head].transform_vector3(Vec3::Z).y)
            .asin()
            .to_degrees();
        println!("hesitate {seconds:.2}s: crouch {crouch:.1}pt, looks up {look:.1} degrees");
        assert!(crouch > 6.0 && look > 5.0);
    }

    /// Joints the body's own vertices follow; prop joints only matter while their prop shows.
    fn body_joints() -> Vec<usize> {
        let Asset { vertices, .. } = Asset::load_bundled_body().unwrap();
        let mut joints: Vec<usize> = vertices
            .iter()
            .flat_map(|v| {
                v.joints
                    .iter()
                    .zip(v.weights)
                    .filter(|(_, w)| *w > 0.0)
                    .map(|(j, _)| usize::from(*j))
            })
            .collect();
        joints.sort_unstable();
        joints.dedup();
        joints
    }

    fn same_body(a: &[Mat4; MAX_JOINTS], b: &[Mat4; MAX_JOINTS]) -> bool {
        body_joints()
            .into_iter()
            .all(|joint| a[joint].abs_diff_eq(b[joint], 1e-4))
    }

    fn viewport_holds(pet: &Pet, sweep: Sweep, yaw: f32) -> bool {
        [0.75, 1.0, 1.25].into_iter().all(|size| {
            let feet = Point::new(500.0, 400.0);
            let area = sweep.project(feet, yaw, size);
            let half = crate::motion::WINDOW_SIZE * size * 0.5;
            let center = feet - Point::new(0.0, f64::from(pet.height_points) * 0.5 * size);
            area.left >= center.x - half
                && area.right <= center.x + half
                && area.top >= center.y - half
                && area.bottom <= center.y + half
        })
    }

    #[test]
    fn naiwa_fishing_hangs_its_line_and_boot_only_past_the_side() {
        let asset = Asset::load(None).unwrap();
        let pet = &asset.pet;
        let fishing = pet.body.props[PropKind::Fishing as usize].unwrap();
        let dip = fishing.dip.unwrap();
        println!("fishing sweep {:?} dip {:?}", fishing.sweep, dip);
        // Everything below the sill is well ahead of the feet, past where the pet stands.
        assert!(dip.min[2] > 70.0 && dip.max[1] < 0.0 && dip.min[1] > -70.0);
        for facing in [-1.0, 1.0] {
            let yaw = facing * pet.walk_yaw;
            assert!(viewport_holds(pet, fishing.sweep, yaw));
            let projected = dip.project(Point::default(), yaw, 1.0);
            let near = if facing > 0.0 {
                projected.left
            } else {
                -projected.right
            };
            println!("facing {facing}: the catch hangs from {near:.1}pt ahead");
            assert!(near > 60.0);
        }
        // The feet stay put; the boot only grows once the line is pulled.
        let body = Asset::load_bundled_body().unwrap().vertices.len();
        let (slip, _) = sole_motion(pet, &asset.vertices[..body], "fishing", false);
        assert!(slip < 0.5, "fishing soles slip {slip}");
        let [boot] = naiwa_joints(["fishing.boot"]);
        let mut animator = Animator::new(&pet.rig, pet.action("fishing", false));
        let size = |pose: &[Mat4; MAX_JOINTS]| pose[boot].transform_vector3(Vec3::Y).length();
        let waiting = size(animator.sample(&pet.rig, 1.3));
        // The false nibble leaves nothing on the line.
        let nibble = size(animator.sample(&pet.rig, 3.6));
        let raised = size(animator.sample(&pet.rig, 5.14));
        assert!(raised > 1.0 && waiting < raised * 0.01 && nibble < raised * 0.01);
        // The yank is still quick, but the boot stays full-sized for the long look.
        assert!(size(animator.sample(&pet.rig, 6.9)) > raised * 0.99);
    }

    #[test]
    fn naiwa_cups_start_and_end_seated_and_every_clip_fits_its_window() {
        let Asset { pet, vertices, .. } = Asset::load(None).unwrap();
        let sit = pet.action("sit", false);
        let seated = *Animator::new(&pet.rig, sit).sample(&pet.rig, pet.body.sit_seconds);
        let cups = pet.action("cups", false);
        let seconds = pet.body.props[PropKind::Cups as usize].unwrap().seconds;
        let mut animator = Animator::new(&pet.rig, cups);
        let body = body_joints();
        for time in [0.0, seconds] {
            let pose = animator.sample(&pet.rig, time);
            for &joint in &body {
                assert!(
                    pose[joint].abs_diff_eq(seated[joint], 1e-4),
                    "joint {joint} at {time}"
                );
            }
        }
        let range = pet.props[PropKind::Cups as usize]
            .as_ref()
            .unwrap()
            .indices
            .clone();
        let cup_vertices: Vec<_> = asset_vertices(&vertices, &range);
        let mut lowest = f32::INFINITY;
        let shown = pet.props[PropKind::Cups as usize]
            .as_ref()
            .unwrap()
            .visible
            .clone();
        for time in sample_times(&pet.rig.clips[cups.clip], 4) {
            if !shown.contains(&f64::from(time)) {
                continue;
            }
            let pose = animator.sample(&pet.rig, f64::from(time));
            for vertex in &cup_vertices {
                lowest = lowest.min(skinned(pose, vertex).y);
            }
        }
        assert!(lowest * pet.points_per_unit > 20.0, "cups dip to {lowest}");
        for kind in PropKind::ALL {
            let motion = pet.body.props[kind as usize].unwrap();
            let yaw = if kind == PropKind::Fishing {
                pet.walk_yaw
            } else {
                REST_YAW
            };
            for facing in [-1.0, 1.0] {
                assert!(
                    viewport_holds(&pet, motion.sweep, facing * yaw),
                    "{}",
                    kind.name()
                );
            }
        }
        let stretch = pet.body.stretch.unwrap();
        assert!(viewport_holds(&pet, stretch.sweep, REST_YAW));
        assert!(viewport_holds(&pet, stretch.sweep, -REST_YAW));
    }

    // M23: the morning wave, rubbing the eyes, and the bump after a closed window.

    #[test]
    fn naiwa_waves_rubs_its_eyes_and_lands_on_its_bottom_without_sinking() {
        let Asset { pet, vertices, .. } = Asset::load_bundled_body().unwrap();
        let points = pet.points_per_unit;
        let idle = pose_of(&pet, "idle", true, 0.0);
        let [hips, head, left, right] = naiwa_joints(["hips", "head", "hand.L", "hand.R"]);
        let at = |pose: &[Mat4; MAX_JOINTS], joint| joint_point(&pet, pose, joint) * points;

        // The wave: from idle and back with the feet planted, the right hand up beside
        // the head and swinging while the left stays on the belly.
        let wave = pet.body.reactions[Reaction::Wave as usize].unwrap();
        assert!((1.8..=2.2).contains(&wave), "{wave}");
        for time in [0.0, wave] {
            assert!(same_body(&pose_of(&pet, "wave", false, time), &idle));
        }
        let action = pet.action("wave", false);
        let (slip, lowest) = planted_slip(&pet, &vertices, action);
        assert!(
            slip < 0.5 && lowest > -0.5,
            "wave slip {slip} lowest {lowest}"
        );
        let mut animator = Animator::new(&pet.rig, action);
        let (mut raised, mut least, mut most, mut steady) = (f32::MIN, f32::MAX, f32::MIN, 0.0_f32);
        for time in sample_times(&pet.rig.clips[action.clip], 4) {
            let pose = *animator.sample(&pet.rig, f64::from(time));
            let hand = at(&pose, right);
            let over = hand.y - at(&pose, head).y;
            raised = raised.max(over);
            if over > 15.0 {
                least = least.min(hand.x);
                most = most.max(hand.x);
            }
            steady = steady.max((at(&pose, left) - at(&idle, left)).length());
        }
        println!(
            "wave {wave:.2}s: hand {raised:.1}pt over the head joint, swinging {:.1}pt; \
             the other hand moves {steady:.1}pt",
            most - least
        );
        assert!(raised > 20.0 && most - least > 8.0 && steady < 4.0);

        // Rubbing the eyes: both hands come up from the belly to the face, in front.
        let slot = pet
            .fidget_clips
            .iter()
            .position(|&clip| pet.rig.clips[clip].name == "rub-eyes")
            .unwrap();
        let rub = Action {
            clip: pet.fidget_clips[slot],
            repeat: false,
            quick_entry: false,
        };
        let mut animator = Animator::new(&pet.rig, rub);
        let face = *animator.sample(&pet.rig, 1.0);
        for (side, hand) in [("left", left), ("right", right)] {
            let lift = at(&face, hand).y - at(&idle, hand).y;
            println!(
                "rub-eyes: {side} hand {lift:.1}pt up, {:.1}pt in front",
                at(&face, hand).z
            );
            assert!(lift > 30.0 && at(&face, hand).z > 20.0);
        }

        // The bump: down on its bottom, the hands rubbing it from behind once half up,
        // never through the floor, and standing on planted feet at the end.
        let bump = pet.body.reactions[Reaction::Bump as usize].unwrap();
        assert!((2.0..=2.5).contains(&bump), "{bump}");
        let seated = pose_of(&pet, "bump", false, 0.0);
        let drop = at(&idle, hips).y - at(&seated, hips).y;
        assert!(drop > 20.0, "{drop}");
        assert!(same_body(&pose_of(&pet, "bump", false, bump), &idle));
        let lowest = lowest_point(&pet, &vertices, "bump");
        let (slip, _) = planted_slip_from(&pet, &vertices, pet.action("bump", false), 0.95);
        println!(
            "bump {bump:.2}s: hips {drop:.1}pt down, lowest {lowest:+.3}pt, standing slip {slip:.3}pt"
        );
        assert!(lowest > -0.5 && slip < 0.5);
        let rubbing = [1.1, 1.3, 1.5, 1.7].into_iter().all(|time| {
            let pose = pose_of(&pet, "bump", false, time);
            let back = at(&pose, hips).z;
            [left, right]
                .into_iter()
                .all(|hand| at(&pose, hand).z < back - 8.0)
        });
        assert!(rubbing);
    }

    fn asset_vertices(vertices: &[Vertex], indices: &Range<u32>) -> Vec<Vertex> {
        let asset = Asset::load(None).unwrap();
        let mut used: Vec<u32> =
            asset.indices[indices.start as usize..indices.end as usize].to_vec();
        used.sort_unstable();
        used.dedup();
        used.into_iter().map(|i| vertices[i as usize]).collect()
    }
}
