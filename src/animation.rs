use glam::{Mat4, Quat, Vec3, Vec4};

pub const MAX_JOINTS: usize = 40;
/// The most joints that share a turn toward the cursor.
pub const MAX_LOOK_JOINTS: usize = 4;
pub const FADE: f64 = 0.2;
const QUICK_FADE: f64 = 0.08;

#[derive(Clone, Copy, Debug)]
pub struct Transform {
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: Vec3,
}

impl Transform {
    fn blend(self, to: Self, weight: f32) -> Self {
        Self {
            translation: self.translation.lerp(to.translation, weight),
            rotation: self.rotation.slerp(to.rotation, weight),
            scale: self.scale.lerp(to.scale, weight),
        }
    }

    pub fn matrix(self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.scale, self.rotation, self.translation)
    }
}

pub struct Node {
    pub parent: Option<usize>,
    pub bind: Transform,
}

pub struct Joint {
    pub node: usize,
    pub inverse_bind: Mat4,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Property {
    Translation,
    Rotation,
    Scale,
}

#[derive(Clone, Copy)]
pub enum Interpolation {
    Step,
    Linear,
    Cubic,
}

impl Interpolation {
    pub fn values_per_key(self) -> usize {
        match self {
            Self::Cubic => 3,
            Self::Linear | Self::Step => 1,
        }
    }
}

pub struct Track {
    pub node: usize,
    pub property: Property,
    pub interpolation: Interpolation,
    pub times: Vec<f32>,
    pub values: Vec<Vec4>,
}

impl Track {
    fn value(&self, key: usize) -> Vec4 {
        match self.interpolation {
            Interpolation::Cubic => self.values[key * 3 + 1],
            Interpolation::Linear | Interpolation::Step => self.values[key],
        }
    }

    pub fn sample(&self, time: f32) -> Vec4 {
        let next = self.times.partition_point(|&key| key <= time);
        if next == 0 || next == self.times.len() {
            return self.value(next.saturating_sub(1));
        }
        let previous = next - 1;
        let from = self.value(previous);
        let to = self.value(next);
        let span = self.times[next] - self.times[previous];
        let weight = (time - self.times[previous]) / span;
        match self.interpolation {
            Interpolation::Step => from,
            Interpolation::Linear if self.property == Property::Rotation => Quat::from_vec4(from)
                .slerp(Quat::from_vec4(to), weight)
                .into(),
            Interpolation::Linear => from.lerp(to, weight),
            Interpolation::Cubic => {
                // glTF stores derivatives per second and expects Hermite interpolation.
                let out_tangent = self.values[previous * 3 + 2] * span;
                let in_tangent = self.values[next * 3] * span;
                let square = weight * weight;
                let cube = square * weight;
                from * (2.0 * cube - 3.0 * square + 1.0)
                    + out_tangent * (cube - 2.0 * square + weight)
                    + to * (3.0 * square - 2.0 * cube)
                    + in_tangent * (cube - square)
            }
        }
    }

    fn apply(&self, time: f32, pose: &mut [Transform]) {
        let value = self.sample(time);
        let node = &mut pose[self.node];
        match self.property {
            Property::Translation => node.translation = value.truncate(),
            Property::Rotation => {
                node.rotation = Quat::from_vec4(value.try_normalize().unwrap_or(Vec4::W));
            }
            Property::Scale => node.scale = value.truncate(),
        }
    }
}

pub struct Clip {
    pub name: String,
    pub tracks: Vec<Track>,
    pub duration: f32,
}

impl Clip {
    fn sample(&self, nodes: &[Node], seconds: f64, repeat: bool, pose: &mut [Transform]) {
        for (local, node) in pose.iter_mut().zip(nodes) {
            *local = node.bind;
        }
        let duration = f64::from(self.duration);
        let time = if duration > 0.0 && repeat {
            seconds.rem_euclid(duration)
        } else {
            seconds.clamp(0.0, duration)
        } as f32;
        for track in &self.tracks {
            track.apply(time, pose);
        }
    }
}

pub struct Rig {
    pub nodes: Vec<Node>,
    pub joints: Vec<Joint>,
    pub clips: Vec<Clip>,
    /// Nodes that turn toward the cursor, each a descendant of the one before, with the
    /// share of the whole turn reached once that node has turned (the last one's is 1).
    pub look: Vec<(usize, f32)>,
}

impl Rig {
    fn global_rotation(&self, pose: &[Transform], node: usize) -> Quat {
        let mut rotation = pose[node].rotation;
        let mut parent = self.nodes[node].parent;
        while let Some(index) = parent {
            rotation = pose[index].rotation * rotation;
            parent = self.nodes[index].parent;
        }
        rotation
    }

    /// Turns the look nodes of a sampled pose by `yaw` about the model's up axis and
    /// `pitch` about its sideways axis (positive looks down), each about its own position.
    fn turn_to_look(&self, pose: &mut [Transform], yaw: f32, pitch: f32) {
        if self.look.is_empty() || (yaw == 0.0 && pitch == 0.0) {
            return;
        }
        let turn = Quat::from_rotation_y(yaw) * Quat::from_rotation_x(pitch);
        let originals: [Quat; MAX_LOOK_JOINTS] = std::array::from_fn(|i| {
            self.look.get(i).map_or(Quat::IDENTITY, |&(node, _)| {
                self.global_rotation(pose, node)
            })
        });
        for (&(node, share), original) in self.look.iter().zip(originals) {
            let target = Quat::IDENTITY.slerp(turn, share) * original;
            let parent = self.nodes[node]
                .parent
                .map_or(Quat::IDENTITY, |index| self.global_rotation(pose, index));
            pose[node].rotation = (parent.inverse() * target).normalize();
        }
    }

    fn skin(&self, pose: &[Transform], globals: &mut [Mat4], palette: &mut [Mat4]) {
        // Nodes are in parent-first order, including any non-joint ancestors.
        for (i, (node, local)) in self.nodes.iter().zip(pose).enumerate() {
            let parent = node.parent.map_or(Mat4::IDENTITY, |parent| globals[parent]);
            globals[i] = parent * local.matrix();
        }
        for (matrix, joint) in palette.iter_mut().zip(&self.joints) {
            *matrix = globals[joint.node] * joint.inverse_bind;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Action {
    pub clip: usize,
    pub repeat: bool,
    pub quick_entry: bool,
}

impl Action {
    fn fade_in(self) -> f64 {
        if self.quick_entry { QUICK_FADE } else { FADE }
    }
}

#[derive(Clone, Copy)]
struct Playback {
    action: Action,
    start: f64,
    phase_offset: f64,
    rate: f64,
}

impl Playback {
    fn new(action: Action, start: f64) -> Self {
        Self {
            action,
            start,
            phase_offset: 0.0,
            rate: 1.0,
        }
    }

    fn sample(self, rig: &Rig, now: f64, pose: &mut [Transform]) {
        rig.clips[self.action.clip].sample(
            &rig.nodes,
            self.phase_offset + (now - self.start).max(0.0) * self.rate,
            self.action.repeat,
            pose,
        );
    }
}

enum Source {
    Playing(Playback),
    Frozen,
}

pub struct Animator {
    current: Playback,
    source: Option<Source>,
    pose: Vec<Transform>,
    from: Vec<Transform>,
    globals: Vec<Mat4>,
    palette: [Mat4; MAX_JOINTS],
    /// The head turn toward the cursor laid over the clips: yaw and pitch.
    look: (f32, f32),
}

impl Animator {
    pub fn new(rig: &Rig, action: Action) -> Self {
        let bind: Vec<_> = rig.nodes.iter().map(|node| node.bind).collect();
        Self {
            current: Playback::new(action, 0.0),
            source: None,
            pose: bind.clone(),
            from: bind,
            globals: vec![Mat4::IDENTITY; rig.nodes.len()],
            palette: [Mat4::IDENTITY; MAX_JOINTS],
            look: (0.0, 0.0),
        }
    }

    /// Turns the rig's look joints toward the cursor on top of whatever plays.
    pub fn set_look(&mut self, turn: (f32, f32)) {
        self.look = turn;
    }

    pub fn select(&mut self, rig: &Rig, action: Action, now: f64, held_at: Option<f64>) {
        if self.current.action == action {
            if let Some(held_at) = held_at {
                self.current.start += now - held_at;
            }
            return;
        }
        let interrupting =
            self.source.is_some() && now - self.current.start < self.current.action.fade_in();
        self.source = Some(if held_at.is_some() || interrupting {
            // Keep the visible pose when leaving a hold or interrupting a fade.
            self.sample_pose(rig, held_at.unwrap_or(now));
            self.from.copy_from_slice(&self.pose);
            Source::Frozen
        } else {
            Source::Playing(self.current)
        });
        self.current = Playback::new(action, now);
    }

    /// Resume an authored hold at its last key without replaying its entry clip.
    pub fn select_held(&mut self, action: Action, seconds: f64, now: f64) {
        self.current = Playback::new(action, now);
        self.source = None;
        self.set_phase(seconds, 0.0, now);
    }

    pub fn set_rate(&mut self, rate: f64, now: f64) {
        // Resizing a walking pet changes its cadence without jumping to another step.
        let playback = &mut self.current;
        playback.phase_offset += (now - playback.start) * (playback.rate - rate);
        playback.rate = rate;
    }

    /// Synchronize a clip (in either direction) to movement already applied to the pet.
    pub fn set_phase(&mut self, seconds: f64, rate: f64, now: f64) {
        let playback = &mut self.current;
        playback.phase_offset = seconds - (now - playback.start).max(0.0) * rate;
        playback.rate = rate;
    }

    fn sample_pose(&mut self, rig: &Rig, now: f64) {
        self.current.sample(rig, now, &mut self.pose);
        let progress =
            ((now - self.current.start) / self.current.action.fade_in()).clamp(0.0, 1.0) as f32;
        if progress >= 1.0 {
            self.source = None;
        }
        if let Some(source) = &self.source {
            if let Source::Playing(playback) = source {
                playback.sample(rig, now, &mut self.from);
            }
            let weight = progress * progress * (3.0 - 2.0 * progress);
            for (target, &from) in self.pose.iter_mut().zip(&self.from) {
                *target = from.blend(*target, weight);
            }
        }
    }

    pub fn sample(&mut self, rig: &Rig, now: f64) -> &[Mat4; MAX_JOINTS] {
        self.sample_pose(rig, now);
        rig.turn_to_look(&mut self.pose, self.look.0, self.look.1);
        rig.skin(&self.pose, &mut self.globals, &mut self.palette);
        &self.palette
    }

    pub fn is_fading(&self) -> bool {
        self.source.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI};

    fn translation_track(interpolation: Interpolation, values: &[f32]) -> Track {
        Track {
            node: 0,
            property: Property::Translation,
            interpolation,
            times: vec![1.0, 3.0],
            values: values
                .iter()
                .map(|&x| Vec4::new(x, 0.0, 0.0, 0.0))
                .collect(),
        }
    }

    #[test]
    fn samples_step_linear_and_time_scaled_cubic_against_hand_calculation() {
        let step = translation_track(Interpolation::Step, &[2.0, 6.0]);
        let linear = translation_track(Interpolation::Linear, &[2.0, 6.0]);
        let cubic = translation_track(Interpolation::Cubic, &[0.0, 2.0, 4.0, 0.0, 6.0, 0.0]);
        assert_eq!(step.sample(0.0).x, 2.0);
        assert_eq!(step.sample(2.0).x, 2.0);
        assert_eq!(step.sample(3.0).x, 6.0);
        assert_eq!(linear.sample(1.5).x, 3.0);
        assert_eq!(linear.sample(4.0).x, 6.0);
        // Halfway: the average plus 1/8 times the scaled outgoing tangent (4 × 2).
        assert_eq!(cubic.sample(2.0).x, 5.0);
    }

    #[test]
    fn interpolates_quaternions_by_the_short_arc_and_normalizes_cubic_keys() {
        let end = -Quat::from_rotation_z(FRAC_PI_2);
        let mut track = Track {
            property: Property::Rotation,
            values: vec![Quat::IDENTITY.into(), end.into()],
            ..translation_track(Interpolation::Linear, &[])
        };
        let turned = Quat::from_vec4(track.sample(2.0)) * Vec3::X;
        assert!(turned.abs_diff_eq(Vec3::new(FRAC_1_SQRT_2, FRAC_1_SQRT_2, 0.0), 1e-6));

        track.interpolation = Interpolation::Cubic;
        track.values = vec![
            Vec4::ZERO,
            Vec4::W,
            Vec4::ZERO,
            Vec4::ZERO,
            Vec4::Z,
            Vec4::ZERO,
        ];
        let mut pose = [bind(Vec3::ZERO, 0.0)];
        track.apply(2.0, &mut pose);
        assert!((pose[0].rotation * Vec3::X).abs_diff_eq(Vec3::Y, 1e-6));
    }

    fn bind(translation: Vec3, angle: f32) -> Transform {
        Transform {
            translation,
            rotation: Quat::from_rotation_z(angle),
            scale: Vec3::ONE,
        }
    }

    #[test]
    fn hierarchy_composes_parent_local_then_inverse_bind() {
        let root = bind(Vec3::new(3.0, 4.0, 0.0), FRAC_PI_2);
        let middle = bind(Vec3::new(2.0, 0.0, 0.0), FRAC_PI_2);
        let end = bind(Vec3::new(1.0, 0.0, 0.0), 0.0);
        let rig = Rig {
            nodes: vec![
                Node {
                    parent: None,
                    bind: root,
                },
                Node {
                    parent: Some(0),
                    bind: middle,
                },
                Node {
                    parent: Some(1),
                    bind: end,
                },
            ],
            joints: vec![Joint {
                node: 2,
                inverse_bind: Mat4::from_translation(-Vec3::X),
            }],
            clips: vec![],
            look: vec![],
        };
        let mut globals = [Mat4::IDENTITY; 3];
        let mut palette = [Mat4::IDENTITY];
        rig.skin(&[root, middle, end], &mut globals, &mut palette);
        // Root rotates middle's offset into +Y, then the combined half turn
        // rotates the end's offset into −X. Inverse bind cancels input (1, 0, 0).
        assert!(
            palette[0]
                .transform_point3(Vec3::X)
                .abs_diff_eq(Vec3::new(2.0, 6.0, 0.0), 1e-6)
        );
        assert!((palette[0].transform_vector3(Vec3::X) + Vec3::X).length() < 1e-6);
    }

    #[test]
    fn the_look_turn_is_shared_down_the_chain_and_reaches_the_last_joint_in_full() {
        // A spine leaning forward, a head on it, and a hand on the head.
        let spine = Transform {
            rotation: Quat::from_rotation_x(0.3),
            ..bind(Vec3::new(0.0, 1.0, 0.0), 0.0)
        };
        let head = bind(Vec3::new(0.0, 0.5, 0.0), 0.0);
        let tip = bind(Vec3::new(0.0, 0.0, 0.2), 0.0);
        let mut rig = Rig {
            nodes: [(None, spine), (Some(0), head), (Some(1), tip)]
                .map(|(parent, bind)| Node { parent, bind })
                .into(),
            joints: vec![],
            clips: vec![],
            look: vec![(0, 0.4), (1, 1.0)],
        };
        let pose = [spine, head, tip];
        let world = |rig: &Rig, pose: &[Transform]| {
            let mut globals = [Mat4::IDENTITY; 3];
            rig.skin(pose, &mut globals, &mut []);
            globals
        };
        let before = world(&rig, &pose);
        let mut turned = pose;
        rig.turn_to_look(&mut turned, 0.5, 0.2);
        let after = world(&rig, &turned);
        let turn = Quat::from_rotation_y(0.5) * Quat::from_rotation_x(0.2);
        let rotation = |m: Mat4| m.to_scale_rotation_translation().1;
        // The head ends up turned by the whole turn, the spine by its share.
        assert!(rotation(after[1]).abs_diff_eq(turn * rotation(before[1]), 1e-5));
        let share = Quat::IDENTITY.slerp(turn, 0.4);
        assert!(rotation(after[0]).abs_diff_eq(share * rotation(before[0]), 1e-5));
        // Each joint turns about its own position, and the rest follows.
        assert!(after[0].w_axis.abs_diff_eq(before[0].w_axis, 1e-6));
        assert!(rotation(after[2]).abs_diff_eq(rotation(after[1]), 1e-5));
        // No turn, or no look joints, leave the pose alone.
        let mut still = pose;
        rig.turn_to_look(&mut still, 0.0, 0.0);
        assert!(
            still
                .iter()
                .zip(&pose)
                .all(|(a, b)| a.rotation == b.rotation)
        );
        rig.look.clear();
        rig.turn_to_look(&mut still, 0.5, 0.2);
        assert!(
            still
                .iter()
                .zip(&pose)
                .all(|(a, b)| a.rotation == b.rotation)
        );
    }

    #[test]
    fn fade_advances_both_clips_and_can_be_interrupted_without_a_jump() {
        let clip = |from, to| Clip {
            name: String::new(),
            tracks: vec![Track {
                times: vec![0.0, 1.0],
                ..translation_track(Interpolation::Linear, &[from, to])
            }],
            duration: 1.0,
        };
        let rig = Rig {
            nodes: vec![Node {
                parent: None,
                bind: bind(Vec3::ZERO, PI),
            }],
            joints: vec![Joint {
                node: 0,
                inverse_bind: Mat4::IDENTITY,
            }],
            clips: vec![clip(0.0, 10.0), clip(20.0, 30.0), clip(40.0, 50.0)],
            look: vec![],
        };
        let action = |clip, repeat| Action {
            clip,
            repeat,
            quick_entry: false,
        };
        let mut animator = Animator::new(&rig, action(0, true));
        animator.select(&rig, action(1, true), 0.3, None);
        let sample = |animator: &mut Animator, time| animator.sample(&rig, time)[0].w_axis.x;
        assert!((sample(&mut animator, 0.3) - 3.0).abs() < 1e-5);
        assert!((sample(&mut animator, 0.4) - 12.5).abs() < 1e-5);
        animator.select(&rig, action(2, false), 0.4, None);
        assert!((sample(&mut animator, 0.4) - 12.5).abs() < 1e-5);
        assert!((sample(&mut animator, 0.6) - 42.0).abs() < 1e-5);
        assert!((sample(&mut animator, 2.0) - 50.0).abs() < 1e-5);

        animator.select(&rig, action(0, true), 2.5, None);
        let frozen = sample(&mut animator, 2.8);
        animator.select(&rig, action(1, true), 3.0, Some(2.8));
        assert!((sample(&mut animator, 3.0) - frozen).abs() < 1e-5);

        let quick = Action {
            quick_entry: true,
            ..action(2, false)
        };
        let from = sample(&mut animator, 3.4);
        animator.select(&rig, quick, 3.4, None);
        assert!((sample(&mut animator, 3.4) - from).abs() < 1e-5);
        assert!((sample(&mut animator, 3.49) - 40.9).abs() < 1e-5);
        assert!(!animator.is_fading());

        // Entering an ordinary clip after a quick one uses the ordinary fade.
        animator.select(&rig, action(0, true), 3.5, None);
        assert!((sample(&mut animator, 3.6) - 21.5).abs() < 1e-5);
        assert!(animator.is_fading());
    }
}
