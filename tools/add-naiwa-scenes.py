#!/usr/bin/env python3
"""Append rain and door animations to Naiwa's M16 GLB without re-exporting.

    blender -b --factory-startup --python-exit-code 1 --python tools/add-naiwa-scenes.py -- source.glb output.glb

Use a separate source file (the GLB before M17/M18). No meshes, skin data, or
prior clips are replaced. Keep the runtime rain umbrella window at [.32, 5.06).
"""

from bisect import bisect_right
from pathlib import Path
import argparse
import math
import runpy
import sys

from mathutils import Matrix, Vector


TOOLS = Path(__file__).resolve().parent
RIG = runpy.run_path(str(TOOLS / 'naiwa-rig.py'))
require, quaternion, quat_xyzw, angles, reach, plant, hermite = (
    RIG[name] for name in ('require', 'quaternion', 'quat_xyzw', 'angles', 'reach', 'plant', 'hermite')
)


def mix(path, a, b, weight):
    if path == 'rotation':
        return quat_xyzw(quaternion(a).slerp(quaternion(b), weight).normalized())
    return tuple(x + (y - x) * weight for x, y in zip(a, b))


class SourceClip:
    """Sample only the existing LINEAR and STEP tracks that a scene needs."""

    def __init__(self, rig, name):
        clip, = (a for a in rig.doc['animations'] if a['name'] == name)
        sample = RIG['float_rows']
        self.tracks = {}
        for channel in clip['channels']:
            target = channel['target']
            key = target['node'], target['path']
            sampler = clip['samplers'][channel['sampler']]
            interpolation = sampler.get('interpolation', 'LINEAR')
            width = 4 if key[1] == 'rotation' else 3
            times = [t for t, in sample(rig.doc, rig.blob, sampler['input'], 'SCALAR', 1)]
            values = sample(rig.doc, rig.blob, sampler['output'], f'VEC{width}', width)
            require(interpolation in ('LINEAR', 'STEP') and len(times) == len(values),
                    f'{name}: unexpected source track layout')
            self.tracks[key] = times, values, interpolation

    def at(self, key, t):
        times, values, interpolation = self.tracks[key]
        i = max(0, bisect_right(times, t) - 1)
        if t <= times[0] or i == len(times) - 1 or interpolation == 'STEP':
            return values[i]
        return mix(key[1], values[i], values[i + 1], (t - times[i]) / (times[i + 1] - times[i]))


class Scenes:
    def __init__(self, doc, blob):
        self.rig = rig = RIG['Rig'](doc, blob, 'idle')
        self.clips = {name: SourceClip(rig, name) for name in ('walk', 'land', 'umbrella', 'poke')}
        self.arms = {side: tuple((rig.index(f'{bone}.{side}'), 'rotation')
                                 for bone in ('collar', 'upper_arm', 'forearm', 'hand'))
                     for side in ('R', 'L')}
        self.legs = tuple((rig.index(f'{bone}.{side}'), 'rotation') for side in ('R', 'L')
                          for bone in ('thigh', 'shin', 'foot'))
        self.body = tuple((rig.index(bone), path) for bone, path in (
            ('hips', 'rotation'), ('hips', 'translation'), ('spine', 'rotation'), ('head', 'rotation')))
        self.canopy = rig.index('umbrella.canopy'), 'scale'
        self.idle_spine = rig.world({}, 'spine')
        self.idle_feet = {side: rig.world({}, f'foot.{side}') for side in ('R', 'L')}

    def blend(self, keys, source, t, weight, tracks):
        if weight > 0:
            clip = self.clips[source]
            for key in tracks:
                keys[key] = mix(key[1], keys.get(key, self.rig.base[key]), clip.at(key, t), weight)

    def walk(self, keys, phase, weight):
        # Keep the existing feet and hip bob but leave both arms free to act.
        self.blend(keys, 'walk', phase % 1., weight, self.legs + self.body)

    def head(self, keys, pitch, yaw, roll):
        # Add an acting beat in scene space rather than the head joint's local axes.
        if pitch or yaw or roll:
            self.rig.turn(keys, 'head', angles(pitch, yaw, roll))

    def reach_door(self, keys, strength, x, y, z, wrist_pitch):
        if strength <= 0:
            return
        # +Z forward, -X Naiwa's right. Local hand +Y points along the fingers.
        fingers = Vector((-.13, .12, .98)).normalized()
        across = Vector((0., 1., 0.)).cross(fingers).normalized()
        palm = Matrix((across, fingers, across.cross(fingers))).transposed().to_quaternion()
        goal = Matrix.LocRotScale(Vector((x, y, z)), angles(wrist_pitch, 0., 0.) @ palm, None)
        reach(self.rig, keys, 'R', goal, strength, pole=Vector((-.56, -.72, -.08)))

    def rain(self, beat):
        t, prop_time, walk, lean, pitch, yaw, roll, squash, shield, tip, shake, flinch = beat
        keys = {}
        rig = self.rig
        self.walk(keys, (t - .9) * 2.0 + .16, walk)
        self.blend(keys, 'land', .1125, squash, self.legs + self.body[:3])
        if squash > 0:
            for side, frame in self.idle_feet.items():
                plant(rig, keys, side, frame.translation, frame.to_quaternion())
        if flinch > 0:
            spine = (rig.index('spine'), 'rotation'), (rig.index('spine'), 'translation')
            self.blend(keys, 'poke', .135, flinch, (*spine, *self.arms['L'][1:]))
        if lean:
            rig.turn(keys, 'spine', angles(lean, 0., 0.))
        self.head(keys, pitch, yaw, roll)

        umbrella = self.clips['umbrella']
        prop_pose = {key: umbrella.at(key, prop_time) for key in self.arms['R']}
        # Hold the silhouette steady while the walk rocks the chest. Lower the
        # hub with the crouch, keeping the canopy turned toward the rain.
        base = rig.world(prop_pose, 'hand.R')
        shift = rig.world(keys, 'spine').translation - self.idle_spine.translation
        offset = Vector((.35 * shift.x, .72 * shift.y - .045 * shield,
                         .35 * shift.z + .045 * shield))
        # Rotate around the grip itself so the wiggle shakes the canopy, not the wrist position.
        goal = Matrix.LocRotScale(base.translation + offset, angles(tip, 0., shake) @ base.to_quaternion(), None)
        fade = max(0., min(1., t / .32, (RAIN[-1][0] - t) / (RAIN[-1][0] - 5.06)))
        # Ease to and from full contact while the prop is off-screen, without changing IK at a cut.
        reach(rig, keys, 'R', goal, fade**2 * (3. - 2. * fade), pole=Vector((-.75, -.52, -.20)))
        keys[self.canopy] = umbrella.at(self.canopy, prop_time)

        # Free arm pumps during the run, then tucks against the chest in the squall.
        if walk:
            swing = math.sin(math.tau * ((t - .9) * 2.0 + .16)) * walk
            rig.turn(keys, 'upper_arm.L', angles(13 * swing, 0., -7 * abs(swing)))
            rig.turn(keys, 'forearm.L', angles(-13 * walk, 0., -8 * walk))
        if shield:
            goal = Matrix.LocRotScale(Vector((.30, 1.49, .58)), angles(-35., 20., 35.), None)
            reach(rig, keys, 'L', goal, .84 * shield, pole=Vector((.61, -.57, -.17)))
        return keys

    def door(self, beat):
        _, phase, gait, lean, tilt, pitch, yaw, roll, contact, x, y, z, wrist = beat
        rig = self.rig
        keys = {}
        self.walk(keys, phase, gait)
        if lean or tilt:
            rig.turn(keys, 'spine', angles(lean, 0., tilt))
        self.head(keys, pitch, yaw, roll)
        self.reach_door(keys, contact, x, y, z, wrist)
        return keys


# Umbrella source time is the retimed clip's time: it starts opening at .79,
# is fully spread at ~1.07, and is folded at ~4.60. The same hand stays on the
# handle until it is safely folded and removed at 5.06 s in this new clip.
# Time, umbrella time, run weight, chest lean, head pitch/yaw/roll, crouch,
# free-hand shield, canopy tip/shake, and flinch. Keep the event cuts as keys.
RAIN = (
    (0.,   0.,  0., 0,   0,   0,  0,   0., 0.,   0,  0,   0.),
    (.09, .08,  0., 0, -16,  -2,  2,   0., 0.,   0,  0,   0.),
    (.16, .16,  0., 0,  -8,   0, -5,   0., 0.,   0,  0,  .16),
    (.25, .27,  0., 0,  21,  -8, -8,   0., 0.,   0,  0,  .85),
    (.32, .32,  0., 0,  15,  -9, -5,   0., 0.,   0,  0,  .54),
    (.50, .62,  0., 4,   4, -13, -2,   0., 0.,   0,  0,   0.),
    (.68, .80,  0., 5, -15,  -7, -3,   0., 0.,   0,  0,   0.),
    (.82, 1.12, .3, 8, -11,  -4, -2,   0., 0.,   0,  0,   0.),
    (.90, 1.24, .7, 9,  -9,   0,  0,   0., 0.,  -5,  0,   0.),
    (1.04,1.33, 1.,10,  -8,   0,  0,   0., 0.,  -6,  0,   0.),
    (2.44,1.41, 1., 9,  -9,   0,  0,   0., 0.,  -6,  0,   0.),
    (2.70,1.46, 0., 2,  -9, -17, -4,   0., 0.,   0,  0,   0.),
    (2.96,1.52, 0., 0, -16, -35, -8,   0., 0.,   0,  0,   0.),
    (3.23,1.46, 0., 0, -14, -30, -6,   0., 0.,   0,  0,   0.),
    (3.35,1.42, 0., 0, -23, -12, -5,   0., 0.,   0,  0,   0.),
    (3.46,1.39, 0., 3,  12,  -4,  4,  .95, .8,  9, -4,   0.),
    (3.67,1.38, 0., 1,   8,   2,  1,  .75, .9,  7,  0,   0.),
    (4.13,1.40, 0., 1,   7,   3, -1,  .75, .9,  7,  0,   0.),
    (4.40,1.42, 0., 0,  -1,  -7, -3,  .32, .4,  6,  0,   0.),
    (4.52,1.42, 0., 0,  -8, -10, -2,   0., 0.,   2,  9,   0.),
    (4.62,1.43, 0., 0,  -8,  -7,  0,   0., 0.,   1,-10,   0.),
    (4.73,1.46, 0., 0,   1,  -7,  0,   0., 0.,   0,  8,   0.),
    (4.83,4.38, 0., 0,   3,  -8, -1,   0., 0.,   0, -7,   0.),
    (4.94,4.66, 0., 0,   5,  -6, -2,   0., 0.,   0,  0,   0.),
    (5.06,5.06, 0., 0,   5,  -5, -1,   0., 0.,   0,  0,   0.),
    (5.30,5.42, 0., 0,   0,   0,  0,   0., 0.,   0,  0,   0.),
)

# Time, walk phase/weight, chest pitch/roll, head pitch/yaw/roll, and right
# hand reach strength/position/pitch. Move the actual cast from the runtime;
# here the feet stride in place and the painted portal stays independent.
DOOR_ENTER = (
    (0.,   .64, 0.,   0,  0,   0,   0,  0,   0., -.44, 1.22, .53,   0),
    (.12,  .64, 0.,   4,  1,   6,  -9,  0,  .15, -.43, 1.26, .65,  -3),
    (.30,  .64, 0.,  10,  2,   6, -13, -2,   1., -.43, 1.28, .79,  -1),
    (.45,  .64, 0.,   5,  3,  -4, -10, -3,   1., -.54, 1.30, .70,   9),
    (.65,  .64, 0.,   8, -2,  -8,  -3,  0,  .87, -.66, 1.40, .70, -10),
    (.81,  .88, .8,   8, -4,  -8,   0,  2, .90, -.68, 1.41, .56, -12),
    (.98, 1.10, 1.,   6, -3,  -6,   4,  3,  .63, -.69, 1.36, .45,  -4),
    (1.17,1.36, .9,   4,  0,  -6,  -5, -2, .35, -.67, 1.26, .38,   9),
    (1.37,1.64, 0.,   0,  2,   4, -18, -5,  .86, -.59, 1.25, .27,  18),
    (1.53,1.64, 0.,  -4,  4,   8, -24, -5,   1., -.53, 1.23, .46,  20),
    (1.65,1.64, 0.,   0,  0,   0,   0,  0,   0., -.50, 1.20, .50,   0),
)

DOOR_EXIT = (
    (0.,   .14, 0.,   0,  0,   0,   0,  0,   0., -.54, 1.23, .49,   0),
    (.13,  .14, 0.,   3,  3,   4,  -7, -2,   .7, -.55, 1.25, .70,    5),
    (.28,  .14, 0.,  11,  6,  -5,  -7, -9,   1., -.62, 1.32, .75,    9),
    (.44,  .14, 0.,  15,  6, -11,  16, -9,   1., -.68, 1.41, .65,   -9),
    (.58,  .14, 0.,   9,  2,  -7,   5, -3,   .9, -.68, 1.40, .59,   -9),
    (.74,  .37, .8,   6,  0,  -8,   0,  0,  .68, -.68, 1.36, .46,   3),
    (.89,  .64, 1.,   5,  0,  -5,  -5, -1,  .33, -.66, 1.28, .29,  16),
    (1.07, .89, .7,   3, -1,   2, -17, -4,  .75, -.65, 1.26, .22,  18),
    (1.20,1.14, 0.,   0,  0,   4, -13, -2,   .8, -.54, 1.24, .39,  17),
    (1.32,1.14, 0.,   0,  0,   1,  -5,  0,   .3, -.50, 1.20, .47,   5),
    (1.40,1.14, 0.,   0,  0,   0,   0,  0,   0., -.49, 1.17, .49,   0),
)


def append_scenes(source):
    doc, blob = RIG['GLB']['load_glb'](source)
    scenes = Scenes(doc, blob)
    writer = RIG['Writer'](doc, blob)
    for name, controls, animate in (
        ('rain', RAIN, scenes.rain),
        ('door-enter', DOOR_ENTER, scenes.door),
        ('door-exit', DOOR_EXIT, scenes.door),
    ):
        beats = list(hermite(controls, rate=30))
        poses = []
        for beat in beats:
            try:
                poses.append(animate(beat))
            except ValueError as error:
                raise ValueError(f'{name} at {beat[0]:.3f} s: {error}') from error
        rig = scenes.rig
        keyed = {key for pose in poses for key in pose if key != scenes.canopy}
        keys = {}
        for key in sorted(keyed):
            rows = []
            for pose in poses:
                row = pose.get(key, rig.base[key])
                if key[1] == 'rotation' and rows and sum(a*b for a, b in zip(rows[-1], row)) < 0:
                    row = tuple(-x for x in row)
                rows.append(row)
            keys[key] = rows
        extra = [(scenes.canopy[0], 'scale', [pose[scenes.canopy] for pose in poses])] if name == 'rain' else ()
        writer.clip(name, rig, beats, keys, extra)
    return writer.finish()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('source', type=Path)
    parser.add_argument('output', type=Path)
    args = parser.parse_args(sys.argv[sys.argv.index('--') + 1:] if '--' in sys.argv else None)
    if args.source.resolve() == args.output.resolve() or (args.output.exists() and args.source.samefile(args.output)):
        parser.error('source and output must be different files')
    args.output.write_bytes(append_scenes(args.source.read_bytes()))


if __name__ == '__main__':
    main()
