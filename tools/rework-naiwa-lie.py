#!/usr/bin/env python3
"""Rebuild Naiwa's lie clip in place on the shipped GLB: sit down, then lie back.

    blender -b --factory-startup --python-exit-code 1 --python tools/rework-naiwa-lie.py -- source.glb output.glb

The clip opens with the sit clip, then Naiwa rocks back onto its back with both hands
still on the belly, the head resting low, just off the floor, and both legs reaching
down toward the floor ahead. It pats the belly twice and wiggles its feet before the
app holds the last key. Every key, the sit's included, is shifted so the lowest point
stays on the floor. The app plays the clip backwards to get up. Edit the tables below
and rerun on the shipped GLB: only sit and idle are read, and the source's own lie clip
is replaced.

Everything else in the GLB (mesh, skin, nodes, the other clips) must decode to the same
bytes, as in tools/rework-naiwa-shows.py.
"""

import argparse
import math
from pathlib import Path
import runpy
import sys

import bpy  # noqa: F401  Initializes mathutils in Blender's Python wheel.
from mathutils import Matrix, Quaternion, Vector


TOOLS = Path(__file__).resolve().parent
RIG = runpy.run_path(str(TOOLS / 'naiwa-rig.py'))
SHOWS = runpy.run_path(str(TOOLS / 'rework-naiwa-shows.py'))
GLB = RIG['GLB']
require, hermite, angles = RIG['require'], RIG['hermite'], RIG['angles']
Rig, quat_xyzw, solve_elbow = RIG['Rig'], RIG['quat_xyzw'], RIG['solve_elbow']
float_rows = RIG['float_rows']

CLIP = 'lie'
SIT = 'sit'  # Played first; its keys are only lowered onto the floor.
RATE = 30  # Keys per second after the sit; LINEAR interpolation between them.

# The rest, in the model's desktop axes (X to its left, Y up, Z ahead). Idle's torso and
# arms, hands on the belly, tip back TILT degrees about PIVOT and lie with the hips where
# the sit left them. The egg's taper holds the head up off the floor, so the upper back
# bends CHEST degrees further back to lay it low; HEAD tips the head forward from there.
TILT, CHEST, HEAD = 90., -10., 0.
PIVOT = Vector((0., .59, 0.))
# Each leg's ankle offset from its hip joint, foot pitch in degrees from idle's flat foot
# (negative turns the toes up), turn about the shin (positive turns the toes out) and the
# direction the knee bends toward: both legs reach down toward the floor ahead, nearly
# straight, toes up and a little apart.
LEGS = {
    'L': (Vector((.15, -.36, .38)), -75., 10., Vector((.15, 1., .30))),
    'R': (Vector((-.17, -.34, .40)), -66., 10., Vector((-.15, 1., .30))),
}
PAT = 13.  # Degrees a forearm lifts the hand off the belly at the top of a pat.

# Seconds after the sit; recline from sitting to lying (0..1); extra head pitch in
# degrees (positive tucks the chin toward the chest); each leg from its sitting pose to
# its rest (0..1); the hands' pat (0 on the belly, 1 lifted); each foot's wiggle, in
# degrees of extra turn about the shin (positive turns the toes out).
SETTLE = (
    # time  recline head  leg.L  leg.R  pat   toes.L toes.R
    (0.00,  0.,     0.,   0.,    0.,    0.,   0.,    0.),
    (0.22,  .12,    5.,   0.,    0.,    0.,   0.,    0.),
    (0.52,  .50,    12.,  .25,   .20,   0.,   0.,    0.),
    (0.80,  .88,    10.,  .75,   .70,   0.,   0.,    0.),
    (1.00,  1.,     2.,   1.,    1.,    0.,   0.,    0.),
    (1.18,  1.,     0.,   1.,    1.,    0.,   0.,    0.),
    (1.32,  1.,     -1.,  1.,    1.,    1.,   0.,    0.),   # Pat...
    (1.44,  1.,     0.,   1.,    1.,    0.,   0.,    0.),
    (1.58,  1.,     -1.,  1.,    1.,    1.,   0.,    0.),   # ...pat.
    (1.72,  1.,     0.,   1.,    1.,    0.,   0.,    0.),
    (1.92,  1.,     0.,   1.,    1.,    0.,   22.,   -22.), # Wiggle the feet...
    (2.12,  1.,     0.,   1.,    1.,    0.,   -22.,  22.),
    (2.32,  1.,     0.,   1.,    1.,    0.,   20.,   -20.),
    (2.52,  1.,     0.,   1.,    1.,    0.,   -16.,  16.),
    (2.80,  1.,     0.,   1.,    1.,    0.,   0.,    0.),   # ...and lie still.
)
TORSO = ('hips', 'spine', 'head')
ARMS = tuple(f'{joint}.{side}' for side in 'LR' for joint in ('collar', 'upper_arm', 'forearm', 'hand'))


def smooth(x):
    x = min(1., max(0., x))
    return x * x * (3 - 2 * x)


def blend(a, b, t, path):
    if path == 'rotation':
        qa, qb = (Quaternion((r[3], r[0], r[1], r[2])) for r in (a, b))
        return quat_xyzw(qa.slerp(qb, t))
    return tuple(x + (y - x) * t for x, y in zip(a, b))


class Clip:
    """One clip's tracks: key times and rows."""

    def __init__(self, doc, blob, name):
        clips = [clip for clip in doc['animations'] if clip['name'] == name]
        require(len(clips) == 1, f'expected one {name} clip')
        self.tracks = {}
        for channel in clips[0]['channels']:
            target = channel['target']
            sampler = clips[0]['samplers'][channel['sampler']]
            kind, width = ('VEC4', 4) if target['path'] == 'rotation' else ('VEC3', 3)
            times = [t for t, in float_rows(doc, blob, sampler['input'], 'SCALAR', 1)]
            rows = float_rows(doc, blob, sampler['output'], kind, width)
            # The exporter writes still tracks with two keys, at most rounding apart (and
            # some as STEP); keep one value so they stay still tracks here too.
            still = all(abs(a - b) < 1e-5 for row in rows for a, b in zip(row, rows[0]))
            require(still or sampler.get('interpolation', 'LINEAR') == 'LINEAR', f'unexpected {name} sampler')
            if still:
                times, rows = times[:1], rows[:1]
            self.tracks[target['node'], target['path']] = times, rows
        self.times = sorted({t for times, _ in self.tracks.values() for t in times})
        self.duration = self.times[-1]

    def value(self, key, time):
        times, rows = self.tracks[key]
        if time <= times[0]:
            return rows[0]
        for i in range(1, len(times)):
            if time <= times[i] + 1e-6:
                u = (time - times[i - 1]) / (times[i] - times[i - 1])
                return rows[i] if u >= 1 - 1e-6 else blend(rows[i - 1], rows[i], u, key[1])
        return rows[-1]


class Recline:
    """Poses after the sit, all built on the sit's last key."""

    def __init__(self, doc, blob, sit):
        self.doc, self.blob = doc, blob
        self.rig = rig = Rig(doc, blob, SIT)
        rig.base = {key: sit.value(key, sit.duration) for key in rig.tracks}
        self.mesh = RIG['body_mesh'](doc, blob)
        self.skin = doc['skins'][0]['joints']
        idle = Rig(doc, blob, 'idle')
        # Every key keeps its lowest point where idle's soles stand; the sit itself ends
        # with the heels a little off the floor.
        standing = {key: sit.value(key, 0.) for key in rig.tracks}
        self.floor = min(p.y for p in self.points(standing))
        self.seated = min(p.y for p in self.points({}, TORSO))
        self.idle_feet = {side: idle.world({}, f'foot.{side}').to_quaternion() for side in 'LR'}
        self.sitting = {}
        for side in 'LR':
            hip, knee, ankle = (rig.world({}, f'{joint}.{side}').translation for joint in ('thigh', 'shin', 'foot'))
            self.sitting[side] = ankle, rig.world({}, f'foot.{side}').to_quaternion(), knee - hip
        self.lengths = {side: tuple((rig.world({}, b).translation - rig.world({}, a).translation).length
                                    for a, b in ((f'thigh.{side}', f'shin.{side}'), (f'shin.{side}', f'foot.{side}')))
                        for side in 'LR'}

        # The rest: idle's hips tipped back about PIVOT, spine, head and arms as in idle,
        # the hips kept where the sit left them, and the back lowered onto the floor.
        rest = {}
        hips = idle.world({}, 'hips')
        tilt = Quaternion((1., 0., 0.), math.radians(-TILT)).to_matrix().to_4x4()
        self.set_world(rest, 'hips', Matrix.Translation(PIVOT) @ tilt @ Matrix.Translation(-PIVOT) @ hips)
        for name in ('spine', 'head', *ARMS):
            rest[rig.index(name), 'rotation'] = idle.base[idle.index(name), 'rotation']
        rig.turn(rest, 'spine', angles(CHEST, 0., 0.))
        rig.turn(rest, 'head', angles(HEAD, 0., 0.))
        ahead = rig.world({}, 'hips').translation.z - rig.world(rest, 'hips').translation.z
        self.shift(rest, Vector((0., 0., ahead)))
        self.shift(rest, Vector((0., self.floor - min(p.y for p in self.points(rest, TORSO)), 0.)))
        self.rest = rest

    def set_world(self, keys, name, matrix):
        node = self.rig.index(name)
        local = self.rig.world(keys, self.rig.parents[node]).inverted() @ matrix
        translation, rotation, _ = local.decompose()
        keys[node, 'translation'] = tuple(translation)
        keys[node, 'rotation'] = quat_xyzw(rotation.normalized())

    def shift(self, keys, offset):
        self.set_world(keys, 'hips', Matrix.Translation(offset) @ self.rig.world(keys, 'hips'))

    def points(self, keys, joints=None):
        positions, weights_joints, weights, binds = self.mesh
        points = RIG['skin_points'](self.doc, self.blob, self.rig, keys, weights_joints, positions, weights, binds)
        if joints is None:
            return points
        wanted = {self.rig.index(name) for name in joints}
        return [p for p, j, w in zip(points, weights_joints, weights)
                if self.skin[j[max(range(4), key=lambda k: w[k])]] in wanted]

    def leg(self, keys, side, ankle, foot, pole):
        """Thigh and shin so the ankle lands on `ankle`, the knee bending toward `pole`."""
        rig = self.rig
        names = [f'{joint}.{side}' for joint in ('thigh', 'shin', 'foot')]
        frames = [rig.world(keys, name) for name in names]
        start, joint, end = (m.translation for m in frames)
        upper, lower = self.lengths[side]
        span = ankle - start
        if span.length > upper + lower - .0025:
            ankle = start + span * ((upper + lower - .0025) / span.length)
        knee, reached = solve_elbow(start, ankle, upper, lower, pole)
        require((reached - ankle).length <= .001, f'{side} leg solve missed its foot')
        thigh = (joint - start).rotation_difference(knee - start) @ frames[0].to_quaternion()
        shin = (end - joint).rotation_difference(ankle - knee) @ frames[1].to_quaternion()
        for name, rotation in zip(names, (thigh, shin, foot)):
            rig.set_rotation(keys, name, rotation)

    def pose(self, recline, head, legs, pat, toes):
        rig, keys = self.rig, {}
        for name in (*TORSO, *ARMS):
            node = rig.index(name)
            for path in ('translation', 'rotation'):
                if (node, path) in self.rest:
                    keys[node, path] = blend(rig.base[node, path], self.rest[node, path], recline, path)
        rig.turn(keys, 'head', angles(head, 0., 0.))
        # The back rolls onto the floor while the feet are still down.
        settled = self.seated + (self.floor - self.seated) * smooth(recline / .6)
        self.shift(keys, Vector((0., settled - min(p.y for p in self.points(keys, TORSO)), 0.)))
        for side, sign, amount, wiggle in zip('LR', (1., -1.), legs, toes):
            offset, pitch, out, pole = LEGS[side]
            hip = rig.world(keys, f'thigh.{side}').translation
            ankle, foot, knee = self.sitting[side]
            target = ankle.lerp(hip + offset, amount)
            shin = (target - hip).normalized()
            raised = (Quaternion(shin, math.radians(-sign * (out + wiggle)))
                      @ Quaternion((1., 0., 0.), math.radians(pitch)) @ self.idle_feet[side])
            self.leg(keys, side, target, foot.slerp(raised, amount), knee.normalized().lerp(pole.normalized(), amount))
            if pat:
                forearm = rig.world(keys, f'forearm.{side}')
                along = rig.world(keys, f'hand.{side}').translation - forearm.translation
                axis = along.cross(Vector((0., 1., 0.))).normalized()
                rig.turn(keys, f'forearm.{side}', Quaternion(axis, math.radians(PAT * pat)))
        return self.ground(keys)

    def ground(self, keys):
        """Shift the whole body so its lowest point is on the floor."""
        self.shift(keys, Vector((0., self.floor - min(p.y for p in self.points(keys)), 0.)))
        return keys


def rework(data):
    doc, blob = GLB['load_glb'](data)
    before = GLB['load_glb'](data)
    sit = Clip(doc, blob, SIT)
    recline = Recline(doc, blob, sit)
    rig = recline.rig
    beats, rows, down = [], {key: [] for key in rig.tracks}, None
    for time in sit.times:
        keys = recline.ground({key: sit.value(key, time) for key in rig.tracks})
        beats.append((time,))
        for key in rig.tracks:
            rows[key].append(keys[key])
    for time, amount, head, left, right, pat, *toes in hermite(SETTLE, RATE):
        if time == 0:
            continue
        keys = recline.pose(amount, head, (left, right), pat, toes)
        beats.append((sit.duration + time,))
        for key in rig.tracks:
            rows[key].append(keys.get(key, rig.base[key]))
        if down is None and min(p.y for p in recline.points(keys, TORSO)) - recline.floor < .002:
            down = sit.duration + time
    for (_, path), values in rows.items():
        if path == 'rotation':
            for i in range(1, len(values)):
                if sum(a * b for a, b in zip(values[i], values[i - 1])) < 0:
                    values[i] = tuple(-v for v in values[i])
    moving = {key: values for key, values in rows.items() if any(v != values[0] for v in values)}

    names = [clip['name'] for clip in doc['animations']]
    doc['animations'] = [clip for clip in doc['animations'] if clip['name'] != CLIP]
    writer = SHOWS['SharedWriter'](doc, blob)
    rig.base = {key: values[0] for key, values in rows.items()}
    writer.clip(CLIP, rig, beats, moving)
    clips = {clip['name']: clip for clip in doc['animations']}
    doc['animations'] = [clips[name] for name in names]
    packed = SHOWS['compact'](doc, writer.blob)
    SHOWS['check_kept'](before, (doc, packed), {CLIP})
    output = GLB['dump_glb'](doc, packed)
    require(len(output) <= 1_500_000, f'GLB exceeds 1.5 MB ({len(output)} bytes)')

    end = {key: values[-1] for key, values in rows.items()}
    belly = rig.world(end, 'spine').to_quaternion() \
        @ Rig(doc, packed, 'idle').world({}, 'spine').to_quaternion().inverted() @ Vector((0., 0., 1.))
    print(f'{CLIP}: {beats[-1][0]:.2f} s, {len(beats)} keys; floor {recline.floor:.4f}, '
          f'seated back {recline.seated:.4f}')
    toes = [rig.world(end, f'foot.{side}').to_quaternion() @ Vector((0., 1., 0.)) for side in 'LR']
    print(f'back on the floor from {down:.2f} s; resting toes point '
          + ', '.join(f'({t.x:+.2f}, {t.y:+.2f}, {t.z:+.2f})' for t in toes))
    print(f'resting belly direction ({belly.x:.3f}, {belly.y:.3f}, {belly.z:.3f}); lowest point of the '
          f'head {min(p.y for p in recline.points(end, ("head",))) - recline.floor:.3f} '
          f'and the rest of the body {min(p.y for p in recline.points(end, ("hips", "spine"))) - recline.floor:.3f} '
          'above the floor')
    print(f'GLB {len(data)} -> {len(output)} bytes')
    return output


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('source', type=Path)
    parser.add_argument('output', type=Path)
    args = parser.parse_args(sys.argv[sys.argv.index('--') + 1:] if '--' in sys.argv else None)
    if args.source.resolve() == args.output.resolve():
        parser.error('source and output must be different files')
    args.output.write_bytes(rework(args.source.read_bytes()))


if __name__ == '__main__':
    main()
