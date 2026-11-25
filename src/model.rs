use crate::animation::{
    Action, Clip, Interpolation, Joint, MAX_JOINTS, Node, Property, Rig, Track, Transform,
};
use crate::motion::{PET_HEIGHT, Point};
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Quat, Vec2, Vec3, Vec4};
use gltf::{animation, buffer, mesh};
use std::error::Error;

pub const PLACEHOLDER: &[u8] = include_bytes!("../assets/pets/placeholder/model.glb");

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

pub struct Pet {
    pub rig: Rig,
    pub origin: Vec3,
    pub points_per_unit: f32,
    pub shadow_half_width: f32,
    capsules: Vec<Capsule>,
}

pub struct Asset {
    pub pet: Pet,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
}

impl Asset {
    pub fn from_glb(bytes: &[u8]) -> LoadResult<Self> {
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
        for primitive in mesh.primitives() {
            append_primitive(primitive, blob, joint_count, &mut vertices, &mut indices)?;
        }
        let bounds = Bounds::of(vertices.iter().map(|vertex| Vec3::from(vertex.position)))
            .ok_or("GLB mesh has no vertices")?;
        let height = bounds.max.y - bounds.min.y;
        if height <= 0.0 || !height.is_finite() {
            return Err("GLB mesh has an invalid height".into());
        }
        let origin = Vec3::new(bounds.center().x, bounds.min.y, bounds.center().z);
        let points_per_unit = PET_HEIGHT / height;
        let capsules = fit_capsules(&vertices, joint_count);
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
        let diameter = bounds.max - bounds.min;
        let shadow_half_width = diameter.x.max(diameter.z) * points_per_unit * 0.66;
        Ok(Self {
            pet: Pet {
                rig: Rig {
                    nodes,
                    joints,
                    clips,
                },
                origin,
                points_per_unit,
                shadow_half_width,
                capsules,
            },
            vertices,
            indices,
        })
    }
}

impl Pet {
    pub fn action(&self, name: &str, repeat: bool) -> Action {
        Action {
            clip: self
                .rig
                .clips
                .iter()
                .position(|clip| clip.name == name)
                .unwrap_or(0),
            repeat,
        }
    }

    pub fn hits(&self, offset: Point, yaw: f32, palette: &[Mat4]) -> bool {
        let offset =
            Vec2::new(offset.x as f32, -offset.y as f32 + PET_HEIGHT * 0.5) / self.points_per_unit;
        let (sin, cos) = yaw.sin_cos();
        self.capsules.iter().any(|capsule| {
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
            (offset - nearest).length_squared() <= capsule.radius * capsule.radius
        })
    }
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

    #[test]
    fn generated_glb_uses_three_joints_and_plays_all_seven_actions() {
        let pet = Asset::from_glb(PLACEHOLDER).unwrap().pet;
        assert_eq!(pet.rig.joints.len(), 3);
        assert_eq!(pet.rig.clips.len(), 7);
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

    #[test]
    fn rejects_non_glb_data() {
        assert!(Asset::from_glb(b"not a model").is_err());
        assert!(Asset::from_glb(&PLACEHOLDER[..16]).is_err());
    }
}
