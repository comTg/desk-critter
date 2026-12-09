#!/usr/bin/env python3
"""Add Naiwa's M23 clips to the shipped GLB, in place:

    blender -b --factory-startup --python-exit-code 1 --python tools/add-naiwa-m23.py -- source.glb output.glb

    rub-eyes  a sleepy fidget: the head droops and tilts, both fists come up to the eyes
              and rub them in small circles, the hands half a turn apart; hands down, a
              drowsy nod, and back to idle
    wave      hello to the user, played facing the screen: the right arm comes up beside
              the head, palm out, and waves three times from the elbow, the head tilted
              toward it and the knees bobbing; the left hand stays on the belly
    bump      the window under it closed and it fell: it lands on its bottom with the legs
              out (the hips' scale squashed for a moment), bounces with the legs kicking
              and the arms flung out, winces with the head thrown back and a shake,
              pushes up into a half-crouch with both hands on its bottom, rubs it in two
              circles and straightens up

rub-eyes and wave start and end on idle's first key, the feet planted. bump starts on the
sit clip's last key lowered onto its bottom, the legs stretched out ahead, and ends on
idle's first key; the feet come back onto their idle spots as it pushes up and stay
planted from there. The arms are too short to reach the bottom while sitting, so it is
rubbed half-risen: bent forward, the hands on the back of the hips below the belly.

Clips with these names in the source are replaced where they are; the others are
appended after the existing clips. Keys are thinned per track and tracks at their node's
rest pose left out, as in tools/add-naiwa-interactions.py, and everything else in the GLB
must decode to the same bytes. Edit the tables and rerun on the shipped GLB.
"""

import argparse
import math
from pathlib import Path
import runpy
import sys

import bpy  # noqa: F401  Initializes mathutils in Blender's Python wheel.
from mathutils import Matrix, Quaternion, Vector


TOOLS = Path(__file__).resolve().parent
INTER = runpy.run_path(str(TOOLS / 'add-naiwa-interactions.py'))
FIDGETS, RIG, SHOWS, GLB, LIE = INTER['FIDGETS'], INTER['RIG'], INTER['SHOWS'], INTER['GLB'], INTER['LIE']
require, hermite, angles, reach = RIG['require'], RIG['hermite'], RIG['angles'], RIG['reach']
quat_xyzw = RIG['quat_xyzw']
POINTS = FIDGETS['POINTS']
BUDGET = {'rub-eyes': 15_000, 'wave': 40_000, 'bump': 40_000}  # Bytes a clip may add.
# The soles and the floor are checked as the app plays the thinned tracks: at every key time
# of any track and at this many steps between each pair, skinning every body vertex.
SUBDIVIDE = 8

# ---------------------------------------------------------------------------------------
# Rub eyes. Seconds; both fists up at the eyes (0..1); the rubbing (0..1 of RUB, the two
# hands half a turn apart); spine lean, head pitch and roll (degrees; positive leans
# forward, looks down and tilts toward the pet's right).
RUB_EYES = (
    # time  fists rub   lean  look  tilt
    (0.00,  0.,   0.,   0.,   0.,   0.),
    (0.28,  .45,  0.,   2.,   8.,   3.),    # Drowsy, the head drooping...
    (0.52,  1.,   0.,   4.,   15.,  6.),    # ...fists to the eyes...
    (0.62,  1.,   1.,   4.,   16.,  6.),    # ...rub, rub...
    (1.40,  1.,   1.,   4.,   16.,  -4.),
    (1.50,  1.,   0.,   4.,   15.,  -2.),
    (1.72,  .35,  0.,   3.,   12.,  0.),    # ...hands down...
    (1.88,  0.,   0.,   2.,   21.,  0.),    # ...a nod...
    (2.02,  0.,   0.,   1.,   5.,   0.),    # ...and up.
    (2.24,  0.,   0.,   0.,   0.,   0.),
)
RUB, RUB_PERIOD, RUB_START = .035, .31, .62  # Circle radius (units) and seconds per turn.
# The eyes in idle's desktop axes (X to the pet's left, Y up, Z ahead): the middle of each
# eye's dark spot and its outward direction, measured from the mesh's vertex colors.
EYES = {'L': (Vector((.151, 2.028, .286)), Vector((.654, .174, .736))),
        'R': (Vector((-.170, 2.023, .286)), Vector((-.650, .154, .744)))}
EYE_BULGE = .04 + .012  # The eye's front, plus a gap for the knuckles.
# Where a fist touches the eye, in hand space: the fingers run along +Y and the palm faces
# -X on the left hand, +X on the right.
KNUCKLES = Vector((-.02, .20, 0.))
# The fingers point up past the eye, tipped in toward the nose and back into the face.
FIST_UP, FIST_IN, FIST_INTO = 1., .35, .55

# ---------------------------------------------------------------------------------------
# Wave. Seconds; the right arm up beside the head (0..1); its swing from the elbow (-1..1
# of SWING degrees, positive toward the head); the knees' bob (units the hips dip); head
# roll toward the waving hand, head pitch and spine roll (degrees; negative pitch looks up).
WAVE = (
    # time  raise swing knees tilt  look  roll
    (0.00,  0.,   0.,   0.,    0.,   0.,   0.),
    (0.36,  1.,  -.3,   .012,  8.,  -4.,   -1.),   # Arm up, palm out...
    (0.52,  1.,   1.,   .030,  12., -6.,   -2.),   # ...wave...
    (0.70,  1.,  -1.,   .006,  12., -6.,   -2.),
    (0.88,  1.,   1.,   .030,  12., -6.,   -2.),   # ...wave...
    (1.06,  1.,  -1.,   .006,  12., -6.,   -2.),
    (1.24,  1.,   1.,   .030,  12., -6.,   -2.),   # ...wave.
    (1.42,  1.,  -1.,   .006,  12., -6.,   -2.),
    (1.58,  1.,   0.,   .004,  8.,  -4.,   -1.),
    (1.98,  0.,   0.,   0.,    0.,   0.,   0.),
)
SWING, FLAP = 26., 10.  # Degrees the forearm and, on top, the hand swing at a swing of 1.
# The raised right arm in idle's desktop axes: the upper arm out to the side a little above
# level, the forearm up from the elbow and leaning out WAVE_OUT degrees, so the hand waves
# beside the head and clear of it. On the way up the wrist passes out to the side.
WAVE_ELBOW = Vector((-.69, 1.62, .11))
WAVE_OUT = 8.
WAVE_PATH = Vector((-.74, 1.36, .44))

# ---------------------------------------------------------------------------------------
# Bump. Seconds; on its bottom (1) or up on its feet (0); the crouch once up (units the
# hips sink; it leans forward with it); the bounce (units up); both legs kicked up
# (degrees); the arms flung out (0..1); spine pitch, head pitch and yaw (degrees; negative
# pitch throws it back, negative yaw turns to the pet's right); both hands on the bottom
# (0..1) and their rubbing (0..1 of BOTTOM_RUB); the squash of the landing (0..1).
BUMP = (
    # time  seat  crouch bounce kick  arms  lean  look  turn  hands rub  squash
    (0.00,  1.,   .14,   0.,    0.,   .50,  4.,   8.,   0.,   0.,   0.,  1.),   # Bump!
    (0.10,  1.,   .14,   .026,  24.,  1.,  -4.,  -4.,   0.,   0.,   0.,  0.),   # A bounce, legs kicking...
    (0.22,  1.,   .14,   0.,    8.,   .70,  2.,   4.,   0.,   0.,   0.,  .4),   # ...down again.
    (0.36,  1.,   .14,   0.,    0.,   .50, -10., -30.,  0.,   0.,   0.,  0.),   # Ouch!
    (0.46,  1.,   .14,   0.,    0.,   .40, -9.,  -26.,  18.,  0.,   0.,  0.),   # A shake...
    (0.56,  1.,   .14,   0.,    0.,   .30, -8.,  -24., -18.,  0.,   0.,  0.),
    (0.66,  1.,   .14,   0.,    0.,   .15, -4.,  -12.,  0.,   .2,   0.,  0.),
    (1.04,  0.,   .14,   0.,    0.,   0.,   0.,   6.,  -12.,  1.,   0.,  0.),   # Up into a crouch, hands on the bottom...
    (1.12,  0.,   .14,   0.,    0.,   0.,   0.,   8.,  -14.,  1.,   1.,  0.),   # ...rub, rub...
    (1.76,  0.,   .14,   0.,    0.,   0.,   0.,   8.,  -14.,  1.,   1.,  0.),
    (1.84,  0.,   .13,   0.,    0.,   0.,   0.,   6.,  -10.,  1.,   0.,  0.),
    (2.30,  0.,   0.,    0.,    0.,   0.,   0.,   0.,   0.,   0.,   0.,  0.),   # ...and up.
)
BOTTOM_RUB, BOTTOM_PERIOD, BOTTOM_START = .045, .32, 1.12
# Seated: the sit's last key moved by SEAT_SHIFT (back and down onto the bottom), each
# ankle out ahead on its heel (left side; the right mirrors it) with the toes SEAT_TOES
# degrees further up. Getting up, the feet are back on their idle spots by FEET_FIRST of
# the way, lifted FEET_LIFT units as they go, and the hips wait for HIPS_WAIT of it.
SEAT_SHIFT = Vector((0., -.16, -.12))
SEAT_ANKLE = Vector((.37, .16, .20))
SEAT_TOES = 25.
FEET_FIRST, FEET_LIFT, HIPS_WAIT = .55, .03, .2
SQUASH = (.05, -.08, .05)  # The hips' scale at the squash's peak, less one.
SEAT_CLEARANCE = .003
# Each crouch unit leans the hips forward and arches the back against it (degrees), and
# moves the hips back (units).
CROUCH_HIPS, CROUCH_BACK, CROUCH_AFT = 280., -130., .35
# The left hand's palm on the bottom, in idle's desktop axes, and the surface's outward
# direction there; the right mirrors it. The palm's middle in hand space.
BOTTOM = (Vector((.371, .776, -.344)), Vector((.731, -.339, -.592)))
PALM = Vector((-.062, .14, -.015))


def smooth(x):
    x = min(1., max(0., x))
    return x * x * (3. - 2. * x)


def mirror(v, side):
    """A point or direction given for the left side (or left hand), for either side."""
    return v if side == 'L' else Vector((-v.x, v.y, v.z))


def set_world(rig, keys, name, matrix):
    node = rig.index(name)
    local = rig.world(keys, rig.parents[node]).inverted() @ matrix
    translation, rotation, _ = local.decompose()
    keys[node, 'translation'] = tuple(translation)
    keys[node, 'rotation'] = quat_xyzw(rotation.normalized())


def hand_frame(side, fingers, palm):
    """The hand's world rotation with the fingers along `fingers` and the palm facing
    `palm`."""
    y = fingers.normalized()
    n = (palm - y * palm.dot(y)).normalized()
    x = -n if side == 'L' else n
    z = x.cross(y)
    return Matrix((x, y, z)).transposed().to_quaternion()


class Source:
    """Idle's first key with its helpers, the sit clip, and the floor."""

    def __init__(self, doc, blob):
        self.pose = FIDGETS['Pose'](doc, blob)
        self.rig = rig = self.pose.rig
        self.floor = INTER['Floor'](doc, blob, rig)
        self.sit = LIE['Clip'](doc, blob, 'sit')
        self.idle = {name: rig.world({}, name) for name in ('hips', 'spine', 'head')}
        self.forearm = (rig.world({}, 'hand.R').translation - rig.world({}, 'forearm.R').translation).length
        # The bump's knees bend toward a fixed direction in desktop axes: idle's own knee
        # plane while the leg points down, tipping up as the leg swings forward to sit. A
        # knee that kept the plane it was in could flip across the hip-to-ankle line from
        # one key to the next as the hips turn, and the blend between would sink the foot.
        self.poles = {}
        for side in 'LR':
            hip, knee, ankle = (rig.world({}, f'{joint}.{side}').translation for joint in ('thigh', 'shin', 'foot'))
            axis = (ankle - hip).normalized()
            bend = (knee - hip) - axis * (knee - hip).dot(axis)
            self.poles[side] = bend.normalized() - axis
        self.seated = self.seat()

    def carry(self, keys, joint):
        """How far `joint` has turned from idle, and a function carrying idle points with it."""
        now, idle = self.rig.world(keys, joint), self.idle[joint]
        turn = now.to_quaternion() @ idle.to_quaternion().inverted()
        return turn, lambda point: now.translation + turn @ (point - idle.translation)

    def place(self, keys, side, contact, rotation, local, strength, pole, follow):
        """Reach so that hand-space point `local` lands on `contact` with the hand turned
        to `rotation`, blended by `strength`."""
        if strength <= 0:
            return
        hand = self.rig.world(keys, f'hand.{side}').to_quaternion().slerp(rotation, strength)
        wrist = contact - rotation @ local
        reach(self.rig, keys, side, Matrix.Translation(wrist), strength, pole=pole, follow=follow, hand=hand)

    def plant(self, keys, side, ankle=None, foot=None):
        """Solve thigh and shin so the ankle lands on `ankle` (idle's by default) with the
        foot's world rotation `foot`, the knee bending toward the side's fixed pole."""
        rig, idle = self.rig, self.pose.body.feet[side]
        ankle = idle.translation if ankle is None else ankle
        foot = idle.to_quaternion() if foot is None else foot
        names = [f'{joint}.{side}' for joint in ('thigh', 'shin', 'foot')]
        frames = [rig.world(keys, name) for name in names]
        start, joint, end = (m.translation for m in frames)
        lengths = (joint - start).length, (end - joint).length
        require((ankle - start).length < sum(lengths) - .002, f'{side} leg cannot reach its foot')
        knee, reached = RIG['solve_elbow'](start, ankle, *lengths, self.poles[side])
        require((reached - ankle).length <= .001, f'{side} leg solve missed its foot')
        thigh = (joint - start).rotation_difference(knee - start) @ frames[0].to_quaternion()
        shin = (end - joint).rotation_difference(ankle - knee) @ frames[1].to_quaternion()
        for name, rotation in zip(names, (thigh, shin, foot)):
            rig.set_rotation(keys, name, rotation)

    # -- bump ------------------------------------------------------------------------------

    def seat(self):
        """The sit clip's last key, moved back and down onto the bottom, legs out ahead."""
        rig, keys = self.rig, {key: self.sit.value(key, self.sit.duration) for key in self.rig.tracks}
        set_world(rig, keys, 'hips', Matrix.Translation(SEAT_SHIFT) @ rig.world(keys, 'hips'))
        self.seat_feet = {}
        for side in 'LR':
            foot = rig.world(keys, f'foot.{side}').to_quaternion()
            toes = Quaternion((1., 0., 0.), math.radians(-SEAT_TOES)) @ foot
            self.plant(keys, side, mirror(SEAT_ANKLE, side), toes)
        self.floor.ground(keys, SEAT_CLEARANCE)
        for side in 'LR':
            self.seat_feet[side] = rig.world(keys, f'foot.{side}')
        return keys

    def crouch(self, keys, crouch):
        """Up on its feet, the hips sunk `crouch` units, back a little and leaning forward."""
        pose = self.pose
        pose.hips(keys, back=crouch * CROUCH_AFT, up=-crouch)
        self.rig.turn(keys, 'hips', angles(CROUCH_HIPS * crouch, 0., 0.))
        for side in 'LR':
            self.plant(keys, side)
        self.rig.turn(keys, 'spine', angles(CROUCH_BACK * crouch, 0., 0.))


def rub_eyes(src, row):
    t, fists, rub, lean, look, tilt = row
    pose, rig, keys = src.pose, src.rig, {}
    pose.bend(keys, lean=lean, look=look, tilt=tilt)
    turn, carried = src.carry(keys, 'head')
    for side, offset in (('L', 0.), ('R', math.pi)):
        eye, out = EYES[side]
        out = turn @ out
        front = carried(eye) + out * EYE_BULGE
        inward = turn @ Vector((-1. if side == 'L' else 1., 0., 0.))
        up = turn @ Vector((0., 1., 0.))
        a = math.tau * (t - RUB_START) / RUB_PERIOD + offset
        u = up.cross(out).normalized()
        v = out.cross(u).normalized()
        contact = front + RUB * rub * (math.cos(a) * u + math.sin(a) * v)
        fingers = up * FIST_UP + inward * FIST_IN - out * FIST_INTO
        rotation = hand_frame(side, fingers, inward)
        sign = 1. if side == 'L' else -1.
        src.place(keys, side, contact, rotation, mirror(KNUCKLES, side), fists,
                  Vector((sign * .9, -.7, .1)), .5)
    return keys


def wave(src, row):
    t, raise_, swing, knees, tilt, look, roll = row
    pose, rig, keys = src.pose, src.rig, {}
    if knees:
        pose.hips(keys, up=-knees)
        pose.feet(keys)
    pose.bend(keys, roll=roll, look=look, tilt=tilt)
    if raise_ > 0:
        turn, carried = src.carry(keys, 'spine')
        start = rig.world({}, 'hand.R').translation
        r = smooth(raise_)
        upright = Vector((-math.sin(math.radians(WAVE_OUT)), math.cos(math.radians(WAVE_OUT)), 0.))
        wrist = WAVE_ELBOW + upright * src.forearm
        # A curve from the belly out past the side and up beside the head.
        goal = (1 - r) ** 2 * start + 2 * r * (1 - r) * carried(WAVE_PATH) + r * r * carried(wrist)
        out = turn @ upright
        palm_out = hand_frame('R', out, turn @ Vector((0., 0., 1.)))
        hand = rig.world(keys, 'hand.R').to_quaternion().slerp(palm_out, r)
        shoulder = rig.world(keys, 'upper_arm.R').translation
        pole = (carried(WAVE_ELBOW) - shoulder) * 10.
        reach(rig, keys, 'R', Matrix.Translation(goal), min(1., raise_ * 4.), pole=pole, follow=.25, hand=hand)
        if swing:
            ahead = turn @ Vector((0., 0., 1.))
            rig.turn(keys, 'forearm.R', Quaternion(ahead, math.radians(-SWING * swing * r)))
            rig.turn(keys, 'hand.R', Quaternion(ahead, math.radians(-FLAP * swing * r)))
    return keys


def blend_keys(a, b, weight, rig):
    """Track by track from pose `a` toward pose `b`."""
    out = {}
    for key in set(a) | set(b):
        start = a.get(key, rig.base[key])
        end = b.get(key, rig.base[key])
        out[key] = LIE['blend'](start, end, weight, key[1])
    return out


def bump(src, row):
    t, seat, crouch, bounce, kick, arms, lean, look, turn, hands, rub, squash = row
    pose, rig = src.pose, src.rig
    up = {}
    src.crouch(up, crouch)
    if seat > 0:
        rise = 1. - seat
        keys = blend_keys(src.seated, up, smooth((rise - HIPS_WAIT) / (1. - HIPS_WAIT)), rig)
        if rise > 0:
            # Never into the floor while the hips rise off it.
            low = src.floor.lowest(keys) - src.floor.level
            if low < SEAT_CLEARANCE:
                src.floor.ground(keys, SEAT_CLEARANCE)
        if squash:
            node = rig.index('hips')
            keys[node, 'scale'] = tuple(1. + s * squash for s in SQUASH)
            src.floor.ground(keys, SEAT_CLEARANCE)
        if bounce:
            hips = rig.world(keys, 'hips')
            set_world(rig, keys, 'hips', Matrix.Translation((0., bounce, 0.)) @ hips)
        # The feet: from their seated spots back onto idle's, lifted on the way.
        feet = smooth(rise / FEET_FIRST)
        for side in 'LR':
            seated, idle = src.seat_feet[side], pose.body.feet[side]
            ankle = seated.translation.lerp(idle.translation, feet)
            ankle.y += FEET_LIFT * math.sin(math.pi * feet)
            rotation = seated.to_quaternion().slerp(idle.to_quaternion(), feet)
            if feet < 1:
                src.plant(keys, side, ankle, rotation)
            if kick:
                spine = rig.world(keys, 'spine').to_quaternion() @ src.idle['spine'].to_quaternion().inverted()
                rig.turn(keys, f'thigh.{side}', Quaternion(spine @ Vector((1., 0., 0.)), math.radians(-kick)))
        if feet >= 1:
            for side in 'LR':
                src.plant(keys, side)
    else:
        keys = up
    if lean:
        rig.turn(keys, 'spine', angles(lean, 0., 0.))
    if arms:
        pose.arms_out(keys, arms)
    if look or turn:
        rig.turn(keys, 'head', angles(look, turn, 0.))
    if hands > 0:
        hips, carried = src.carry(keys, 'hips')
        for side, offset in (('L', 0.), ('R', math.pi)):
            spot, out = (mirror(v, side) for v in BOTTOM)
            out = hips @ out
            a = math.tau * (t - BOTTOM_START) / BOTTOM_PERIOD + offset
            u = Vector((0., 1., 0.)).cross(out).normalized()
            v = out.cross(u).normalized()
            contact = carried(spot) + out * .006 + BOTTOM_RUB * rub * (math.cos(a) * u + math.sin(a) * v)
            down = Vector((0., -1., 0.))
            rotation = hand_frame(side, down - out * down.dot(out), -out)
            sign = 1. if side == 'L' else -1.
            src.place(keys, side, contact, rotation, mirror(PALM, side), hands,
                      Vector((sign * .9, .1, -.5)), .5)
    return keys


# Name, table, builder, which ends are idle's first key, the beats whose soles must stay
# planted: all of them, or in the bump those once the feet are back on idle's spots.
CLIPS = (
    ('rub-eyes', RUB_EYES, rub_eyes, 'both', lambda beat: True),
    ('wave', WAVE, wave, 'both', lambda beat: True),
    ('bump', BUMP, bump, 'last', lambda beat: 1. - beat[1] >= FEET_FIRST),
)
NAMES = {name for name, *_ in CLIPS}


def thin_tracks(rig, beats, moving):
    """Each moving track thinned on its own, as in tools/add-naiwa-interactions.py. The hips
    turn here, and their rotation carries the planted legs, so it keeps the legs'
    tolerance; their translation keeps half the usual one."""
    times = [beat[0] for beat in beats]
    tracks = {}
    for key, rows in moving.items():
        limit = FIDGETS['tolerance'](rig, key)
        if key[0] == rig.index('hips'):
            limit = FIDGETS['LEG_TOLERANCE'] if key[1] == 'rotation' else FIDGETS['MOVE_TOLERANCE'] / 2
        kept = INTER['thin'](times, rows, key[1], lambda j: limit)
        tracks[key] = [times[i] for i in kept], [rows[i] for i in kept]
    return tracks


def played_densely(tracks):
    """(time, pose) pairs as the app plays the thinned tracks, each linear between its own
    keys: at every key time of any track and SUBDIVIDE steps between each pair."""
    marks = sorted({t for times, _ in tracks.values() for t in times})
    times = [a + (b - a) * k / SUBDIVIDE for a, b in zip(marks, marks[1:]) for k in range(SUBDIVIDE)]
    times.append(marks[-1])
    return [(t, {key: INTER['sample'](track, t, key[1]) for key, track in tracks.items()}) for t in times]


def without(doc):
    return dict(doc, animations=[clip for clip in doc['animations'] if clip['name'] not in NAMES])


def rework(data):
    doc, blob = GLB['load_glb'](data)
    before = GLB['load_glb'](data)
    src = Source(doc, blob)
    rig = src.rig
    names = [clip['name'] for clip in doc['animations']]
    order = names + [name for name, *_ in CLIPS if name not in names]
    doc['animations'] = [clip for clip in doc['animations'] if clip['name'] not in NAMES]
    writer = SHOWS['SharedWriter'](doc, blob)
    report = []
    for name, table, build, ends, planted in CLIPS:
        beats, moving = INTER['rows_for'](src, rig, table, build, ends)
        tracks = thin_tracks(rig, beats, moving)
        poses = played_densely(tracks)
        # The soles stay planted from the first beat that plants them to the end.
        since = min(beat[0] for beat in beats if planted(beat))
        standing = [keys for time, keys in poses if time >= since - 1e-9]
        slip, _ = FIDGETS['sole_check'](src.pose, doc, blob, standing)
        low, at = min((src.floor.lowest(keys), time) for time, keys in poses)
        lowest = (low - src.floor.level) * POINTS
        require(slip < .5 and lowest > -.5,
                f'{name}: soles slip {slip:.3f} pt from {since:.2f} s, lowest {lowest:.3f} pt at {at:.3f} s')
        all_tracks = dict(rig.tracks)
        rig.tracks = {key: target for key, target in all_tracks.items()
                      if key in tracks or not FIDGETS['at_rest'](doc, rig, key)}
        INTER['write_clip'](writer, name, rig, tracks)
        rig.tracks = all_tracks
        keys = sum(len(times) for times, _ in tracks.values())
        report.append((name, beats[-1][0], keys, len(moving), slip, lowest, len(poses), since))
    clips = {clip['name']: clip for clip in doc['animations']}
    doc['animations'] = [clips[name] for name in order]
    packed = SHOWS['compact'](doc, writer.blob)
    SHOWS['check_kept']((without(before[0]), before[1]), (without(doc), packed), set())
    output = GLB['dump_glb'](doc, packed)
    require(len(output) <= 2_000_000, f'GLB exceeds 2 MB ({len(output)} bytes)')
    counted, sizes = set(), {}
    for clip in doc['animations']:
        sizes[clip['name']] = SHOWS['clip_bytes'](doc, clip, counted)
    for name, seconds, keys, tracks, slip, lowest, checked, since in report:
        clip = clips[name]
        added = sizes[name] + sum(len(str(part)) for part in (clip['channels'], clip['samplers']))
        print(f'{name:9s} {seconds:4.2f} s {keys:4d} keys in {tracks:2d} moving tracks '
              f'{len(clip["channels"]):2d} channels ~{added:6d} bytes; '
              f'soles slip {slip:.3f} pt from {since:.2f} s, lowest {lowest:+.3f} pt at {checked} times')
        require(added <= BUDGET[name], f'{name} adds about {added} bytes')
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
