#!/usr/bin/env python3
"""Append one of Naiwa's M16 body-only reactions to a trusted GLB, without re-exporting:

    ride      arms out to steady itself on a window carried sideways; the app holds
              the pose at 0.50 s (pet.toml ride-hold-seconds) while the window moves
    stretch   after getting up: hands overhead, up on the toes, then relax
    hesitate  before a jump to another window: crouch and look across

Run with Blender (or a Python interpreter with bpy), for example:
    blender -b --factory-startup --python-exit-code 1 --python tools/add-naiwa-reactions.py -- --clip ride source.glb output.glb
Each clip starts and ends at idle's first key, except hesitate, which ends crouched to
lead into the jump. The feet stay on their idle contact; stretch rocks onto the toe tips.
To change a clip in the shipped GLB, edit its table and run tools/rework-naiwa-shows.py.
"""

import argparse
import math
from pathlib import Path
import runpy
import sys

import bpy  # noqa: F401  Initializes mathutils in Blender's Python wheel.
from mathutils import Matrix, Quaternion, Vector


RIG = runpy.run_path(str(Path(__file__).with_name('naiwa-rig.py')))
require, angles, hermite = RIG['require'], RIG['angles'], RIG['hermite']
reach, plant, Rig, Writer = RIG['reach'], RIG['plant'], RIG['Rig'], RIG['Writer']

RATE = 30  # glTF keys per second; LINEAR interpolation between them.

# Seconds, crouch (model units), arm spread, body roll and head pitch (degrees; positive
# pitch looks down). The pose at 0.50 s is the one held while the window keeps moving.
# Once it stops: a wobble to find the balance, a look down at the window, arms down, and
# two pats on the belly (spread 0 is idle's hands on the belly).
RIDE = (
    (0.00, 0.,   0.,   0.,   0.),
    (0.12, .015, .30,  2.5,  -3.),
    (0.28, .045, .86, -3.,   -1.),
    (0.40, .052, 1.,   1.5,   2.),
    (0.50, .050, 1.,   0.,    3.),
    (0.74, .056, .98,  4.,    1.),   # Wobble.
    (0.98, .050, 1.,  -3.,    3.),
    (1.20, .048, .96,  1.5,   2.),
    (1.42, .046, .92,  0.,    4.),
    (1.90, .030, .50,  0.,    9.),   # Looks down at the window.
    (2.30, .012, .10,  0.,   10.),
    (2.50, .008, 0.,   0.,    8.),
    (2.68, .006, .30,  0.,    4.),   # Pat...
    (2.84, .004, 0.,   0.,    6.),
    (3.00, .002, .30,  0.,    3.),   # ...pat.
    (3.16, 0.,   0.,   0.,    4.),
    (3.60, 0.,   0.,   0.,    0.),
)
RIDE_HOLD = 0.50

# Seconds, arm raise (0 belly, .5 out to the side, 1 overhead), back arch, heel lift
# (degrees about the toe tips), head pitch and body roll: a tremble on the toes, a lean
# to each side with the arms up, a big yawn with the head back, then a shake-out.
STRETCH = (
    (0.00, 0.,  0.,   0.,   0.,  0.),
    (0.30, .20, -1.,  0.,  -3.,  0.),
    (0.70, .62, -4.,  5.,  -9.,  0.),
    (1.10, 1.,  -9.,  14., -17., 0.),
    (1.30, 1.,  -10., 15., -18., 1.8),   # Tremble on the toes.
    (1.46, 1.,  -9.,  15., -17., -1.8),
    (1.62, 1.,  -10., 14., -18., 1.4),
    (1.78, 1.,  -9.,  15., -17., -1.4),
    (1.98, 1.,  -8.,  8.,  -14., 0.),
    (2.40, 1.,  -6.,  2.,  -10., 9.),    # Lean to one side...
    (2.62, 1.,  -6.,  2.,  -10., 9.),
    (3.04, 1.,  -6.,  2.,  -10., -9.),   # ...and the other.
    (3.26, 1.,  -6.,  2.,  -10., -9.),
    (3.62, 1.,  -9.,  4.,  -22., 0.),    # Yawn.
    (3.86, 1.,  -9.,  4.,  -23., 1.5),
    (4.04, 1.,  -9.,  4.,  -22., -1.5),
    (4.36, .70, -5.,  1.,  -9.,  0.),
    (4.70, .30, -1.,  0.,  -2.,  0.),
    (4.86, .22, 0.,   0.,   1.,  2.5),   # Shake it out.
    (5.00, .14, 0.,   0.,   0., -2.5),
    (5.14, .08, 0.,   0.,   1.,  1.5),
    (5.36, .02, 0.,   0.,   0.,  0.),
    (5.60, 0.,  0.,   0.,   0.,  0.),
)

# Seconds, crouch, forward lean, head pitch and yaw. Size up the gap, rock forward and
# think better of it, shake the head, then crouch again; it ends low, ready to spring.
HESITATE = (
    (0.00, 0.,   0.,  0.,   0.),
    (0.18, .080, 7., -12.,  0.),
    (0.34, .125, 12., -24., 0.),
    (0.52, .132, 13., -27., 0.),
    (0.70, .150, 19., -20., 0.),   # Rocks forward...
    (0.86, .070, 3.,  -16., 0.),   # ...and back.
    (1.00, .060, 2.,  -14., 9.),   # Head shake.
    (1.10, .060, 2.,  -14., -9.),
    (1.20, .065, 3.,  -16., 4.),
    (1.36, .125, 12., -25., 0.),
    (1.54, .140, 14., -26., 0.),
    (1.72, .155, 16., -22., 0.),
)


class Body:
    """Idle's first key, its planted feet and the toe tips a stretch rocks onto."""

    def __init__(self, doc, blob):
        self.rig = rig = Rig(doc, blob, 'idle')
        self.hips = rig.index('hips')
        self.feet = {side: rig.world({}, f'foot.{side}') for side in 'LR'}
        positions, joints, weights, binds = RIG['body_mesh'](doc, blob)
        points = RIG['skin_points'](doc, blob, rig, {}, joints, positions, weights, binds)
        skin = doc['skins'][0]['joints']
        self.toes = {}
        for side in 'LR':
            foot = skin.index(rig.index(f'foot.{side}'))
            sole = [p for p, j, w in zip(points, joints, weights)
                    if j[max(range(4), key=lambda k: w[k])] == foot and p.y < .03]
            require(sole, f'no sole points on foot.{side}')
            self.toes[side] = Vector((self.feet[side].translation.x, min(p.y for p in sole),
                                      max(p.z for p in sole)))

    def ankle(self, side, heel):
        """Where the ankle goes when the foot rolls up `heel` degrees about its toe tip."""
        tip, foot = self.toes[side], self.feet[side]
        return tip + Quaternion((1, 0, 0), math.radians(heel)) @ (foot.translation - tip)

    def move_hips(self, keys, offset):
        """Shift the hips in desktop axes; their local frame is turned from the desktop's."""
        x, y, z = self.rig.base[self.hips, 'translation']
        parent = self.rig.world(keys, self.rig.parents[self.hips]).to_quaternion()
        local = parent.inverted() @ offset
        keys[self.hips, 'translation'] = (x + local.x, y + local.y, z + local.z)

    def keep_feet(self, keys, heel=0.):
        """Plant both feet; with `heel` degrees, roll them up about the toe tips."""
        turn = Quaternion((1, 0, 0), math.radians(heel))
        for side in 'LR':
            plant(self.rig, keys, side, self.ankle(side, heel), turn @ self.feet[side].to_quaternion())

    def heel_rise(self, heel):
        """How far the hips can follow the ankles up without straining either leg."""
        rises = [self.ankle(side, heel) - self.feet[side].translation for side in 'LR']
        return Vector((0., min(r.y for r in rises), sum(r.z for r in rises) / 2))


def tracks(rig, poses):
    """One row per beat for every track any beat moved; untouched beats hold the base."""
    moved = {key for keys in poses for key in keys}
    frames = {key: [keys.get(key, rig.base[key]) for keys in poses] for key in moved}
    for (_, path), rows in frames.items():
        if path == 'rotation':
            for i in range(1, len(rows)):
                if sum(a*b for a, b in zip(rows[i], rows[i-1])) < 0:
                    rows[i] = tuple(-v for v in rows[i])
    return frames


def follow_forearm(rig, keys, side, goal, strength, pole, follow):
    """The hand's world rotation that keeps the wrist as it rests on the forearm, once the
    arm is solved toward `goal`."""
    lower = rig.world(keys, f'forearm.{side}').to_quaternion()
    hand = rig.world(keys, f'hand.{side}').to_quaternion()
    trial = dict(keys)
    reach(rig, trial, side, Matrix.Translation(goal), strength, pole=pole, follow=follow, hand=hand)
    return rig.world(trial, f'forearm.{side}').to_quaternion() @ lower.inverted() @ hand


def arm(rig, keys, side, goal, strength, pole, follow):
    if strength > 0:
        hand = follow_forearm(rig, keys, side, goal, strength, pole, follow)
        reach(rig, keys, side, Matrix.Translation(goal), strength, pole=pole, follow=follow, hand=hand)


def ride(body):
    rig = body.rig
    beats = list(hermite(RIDE, RATE))
    poses = []
    for _, crouch, spread, roll, look in beats:
        keys = {}
        body.move_hips(keys, Vector((0., -crouch, -crouch*.25)))
        body.keep_feet(keys)
        rig.turn(keys, 'spine', angles(0., 0., roll))
        rig.turn(keys, 'head', angles(look, 0., -roll*.6))
        spine = rig.world(keys, 'spine')
        for side, sign in (('L', 1.), ('R', -1.)):
            # Out to the side at shoulder height, a little forward.
            goal = spine @ Vector((sign*.98, .60, .16))
            arm(rig, keys, side, goal, spread, Vector((sign*.25, -1., -.35)), .45)
        poses.append(keys)
    return beats, tracks(rig, poses)


def stretch(body):
    rig = body.rig
    beats = list(hermite(STRETCH, RATE))
    poses = []
    for _, raised, arch, heel, look, roll in beats:
        keys = {}
        body.move_hips(keys, body.heel_rise(heel))
        body.keep_feet(keys, heel)
        rig.turn(keys, 'spine', angles(arch, 0., roll))
        rig.turn(keys, 'head', angles(look, 0., -roll))
        spine = rig.world(keys, 'spine')
        for side, sign in (('L', 1.), ('R', -1.)):
            # Sweep out past the round head, then up into a wide Y above the shoulders.
            beside = spine @ Vector((sign*.76, .58, .14))
            above = spine @ Vector((sign*.62, 1.10, -.06))
            if raised <= .5:
                goal, strength = beside, raised / .5
            else:
                goal, strength = beside.lerp(above, (raised - .5) / .5), 1.
            arm(rig, keys, side, goal, strength, Vector((sign*.9, -.2, -.4)), .7)
        poses.append(keys)
    return beats, tracks(rig, poses)


def hesitate(body):
    rig = body.rig
    beats = list(hermite(HESITATE, RATE))
    poses = []
    for _, crouch, lean, look, shake in beats:
        keys = {}
        body.move_hips(keys, Vector((0., -crouch, -crouch*.35)))
        body.keep_feet(keys)
        rig.turn(keys, 'spine', angles(lean, 0., 0.))
        rig.turn(keys, 'head', angles(look, shake, 0.))
        poses.append(keys)
    return beats, tracks(rig, poses)


CLIPS = {'ride': ride, 'stretch': stretch, 'hesitate': hesitate}


def append(source, name):
    doc, original = RIG['GLB']['load_glb'](source)
    require(all(a['name'] != name for a in doc['animations']), f'source already has {name}')
    body = Body(doc, original)
    beats, frames = CLIPS[name](body)
    writer = Writer(doc, original)
    writer.clip(name, body.rig, beats, frames)
    return writer.finish()


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--clip', choices=sorted(CLIPS), required=True)
    parser.add_argument('source', type=Path)
    parser.add_argument('output', type=Path)
    argv = sys.argv[sys.argv.index('--') + 1:] if '--' in sys.argv else sys.argv[1:]
    args = parser.parse_args(argv)
    if args.source.resolve() == args.output.resolve():
        parser.error('source and output must be different files')
    args.output.write_bytes(append(args.source.read_bytes(), args.clip))


if __name__ == '__main__':
    main()
