#!/usr/bin/env python3
"""Add Naiwa's M21 reactions to the shipped GLB, in place:

    blender -b --factory-startup --python-exit-code 1 --python tools/add-naiwa-interactions.py -- source.glb output.glb

    startle    a cursor rushes past: a flinch, a jump with the arms flung out, a crouched
               landing; the head is level again by 0.35 s so the app can turn it toward
               where the cursor went
    nuzzle     strokes over the head: up on its toes into the "hand", the head rubbing side
               to side, then two contented pats on the belly
    tickle     the stroking goes on: a giggle, a flop onto its back, rolling and kicking,
               then back up the way it went down
    dizzy      after a shake: the head and body wobble round, two stumbling steps forward
               and back, a head shake; the app turns the pet through the front and back
    sleep-lie  asleep on its back: one slow breath, looping, from the lie clip's last key
    sleep-sit  asleep sitting up, the head drooped: one slow breath, looping
    wake-lie   woken on its back: a start, the head up to look to each side, back to rest
    wake-sit   woken sitting: a start out of the droop, a look to each side, sitting

startle, nuzzle, tickle and dizzy start and end on idle's first key; tickle's middle is the
lie clip, played fast down and back up. The sleeping and waking clips start and end on the
lie or sit clip's last key, except sleep-sit, which loops on the drooped head that wake-sit
starts from. Clips with these names in the source are replaced where they are; the others
are appended. Keys are thinned and tracks at their node's rest pose left out, as in
tools/add-naiwa-fidgets.py, and everything else in the GLB must decode to the same bytes.
Edit the tables and rerun on the shipped GLB; pet.toml maps the clips under [animations].
"""

import argparse
import math
from pathlib import Path
import runpy
import sys

import bpy  # noqa: F401  Initializes mathutils in Blender's Python wheel.
from mathutils import Matrix, Quaternion, Vector


TOOLS = Path(__file__).resolve().parent
FIDGETS = runpy.run_path(str(TOOLS / 'add-naiwa-fidgets.py'))
LIE = runpy.run_path(str(TOOLS / 'rework-naiwa-lie.py'))
RIG, SHOWS, GLB = FIDGETS['RIG'], FIDGETS['SHOWS'], FIDGETS['GLB']
require, hermite, angles = RIG['require'], RIG['hermite'], RIG['angles']
Rig, quat_xyzw = RIG['Rig'], RIG['quat_xyzw']
POINTS = FIDGETS['POINTS']
BUDGET = 40_000  # Bytes a clip may add to the GLB.

PAT = 26.  # Degrees a forearm lifts the hand off the belly at the top of a pat.
ARMS_OUT = FIDGETS['ARMS_OUT']

# Seconds, hips back and up (units), spine lean and head pitch (degrees; positive leans
# forward and looks down), head yaw, both feet up (units) and the arms flung out (0..1).
STARTLE = (
    # time  back   up     lean  look  turn  feet  arms
    (0.00,  0.,    0.,    0.,   0.,   0.,   0.,   0.),
    (0.07,  0.,   -.018,  4.,   6.,   0.,   0.,   .06),   # A flinch...
    (0.16,  .022,  .125, -12., -24.,  0.,   .100, .95),   # ...and a jump, arms flung out.
    (0.27,  .030,  .095, -10., -19.,  0.,   .070, .85),
    (0.38,  .030, -.004,  4.,   2.,   0.,   0.,   .40),   # Lands...
    (0.50,  .024, -.030,  8.,   8.,   0.,   0.,   .28),   # ...knees giving.
    (0.70,  .016, -.012,  5.,   4.,   0.,   0.,   .16),
    (0.95,  .006, -.002,  2.,   1.,   0.,   0.,   .05),
    (1.20,  0.,    0.,    0.,   0.,   0.,   0.,   0.),
)

# Seconds, spine lean and roll, head pitch, yaw and roll (degrees), heels up about the toe
# tips (degrees) and the pats (0 on the belly, 1 lifted).
NUZZLE = (
    # time  lean  roll  look  turn  tilt  heel  pat
    (0.00,  0.,   0.,   0.,   0.,   0.,   0.,   0.),
    (0.32, -5.,   0.,  -16.,  0.,   12.,  7.,   0.),    # Up into the hand, head tilted.
    (0.62, -6.,   9.,  -19.,  12.,  25.,  10.,  0.),    # Rub...
    (0.92, -6.,  -8.,  -19., -10., -10.,  10.,  0.),
    (1.22, -6.,   9.,  -19.,  12.,  25.,  10.,  0.),
    (1.52, -6.,  -8.,  -19., -10., -10.,  10.,  0.),
    (1.82, -5.,   4.,  -15.,  5.,   16.,  7.,   0.),    # ...mm.
    (2.12, -1.,   0.,  -2.,   0.,   2.,   0.,   0.),
    (2.30,  0.,   0.,   5.,   0.,   0.,   0.,   1.),    # Pat...
    (2.44,  0.,   0.,   6.,   0.,   0.,   0.,   0.),
    (2.60,  0.,   0.,   5.,   0.,   0.,   0.,   1.),    # ...pat.
    (2.76,  0.,   0.,   3.,   0.,   0.,   0.,   0.),
    (3.00,  0.,   0.,   0.,   0.,   0.,   0.,   0.),
)

# Seconds, how far down the lie clip (0 standing, 1 on its back), the roll side to side
# and the kicks (0..1), and the giggle shaking it (0..1).
LIE_DOWN = 1.83  # The lie clip's time on its back, before the pats.
TICKLE = (
    # time  lie    roll  kick  giggle
    (0.00,  0.,    0.,   0.,   0.),
    (0.10,  0.,    0.,   0.,   1.),    # A giggle...
    (0.28,  0.,    0.,   0.,   1.),
    (0.36,  .05,   0.,   0.,   .5),    # ...and down it goes.
    (0.95,  1.,    0.,   0.,   .3),    # On its back...
    (1.15,  1.,    .6,   .6,   .8),
    (1.40,  1.,    1.,   1.,   1.),    # ...rolling and kicking.
    (2.10,  1.,    1.,   1.,   1.),
    (2.35,  1.,    .4,   .4,   .6),
    (2.50,  1.,    0.,   0.,   .3),
    (3.15,  .05,   0.,   0.,   .2),    # Back up.
    (3.28,  0.,    0.,   0.,   .4),
    (3.50,  0.,    0.,   0.,   0.),
)
ROLL, ROLL_PERIOD, KICK, KICK_RATE, GIGGLE_RATE = 24., .7, 20., 2.2, 4.5
# Degrees the legs may stray from the samples once off the floor, where nothing is planted.
LOOSE = 1.6
CLEARANCE = .004  # Units the rolling body keeps off the floor.

# Seconds, the wobble (0..1), each foot back and up (units; negative back steps forward),
# the arms out (0..1) and a head shake (0..1). Each foot lifts before it travels.
DIZZY = (
    # time  wobble l.back l.up  r.back r.up  arms  shake
    (0.00,  0.,   0.,    0.,   0.,    0.,   0.,   0.),
    (0.25,  .8,   0.,    0.,   0.,    0.,   .25,  0.),
    (0.55,  1.,   0.,    0.,   0.,    0.,   .35,  0.),
    (0.62,  1.,   0.,    .028, 0.,    0.,   .38,  0.),   # Left foot up...
    (0.70,  1.,  -.030,  .045, 0.,    0.,   .40,  0.),   # ...stumbles forward...
    (0.78,  1.,  -.060,  .028, 0.,    0.,   .40,  0.),
    (0.84,  1.,  -.060,  0.,   0.,    0.,   .38,  0.),   # ...and down.
    (0.98,  1.,  -.060,  0.,   0.,    .028, .40,  0.),   # Right foot up...
    (1.06,  1.,  -.060,  0.,   .025,  .045, .40,  0.),   # ...back...
    (1.14,  1.,  -.060,  0.,   .050,  .028, .38,  0.),
    (1.20,  1.,  -.060,  0.,   .050,  0.,   .36,  0.),   # ...and down.
    (1.36,  .9,  -.060,  .028, .050,  0.,   .30,  0.),   # Left foot back in...
    (1.44,  .85, -.030,  .040, .050,  0.,   .28,  0.),
    (1.52,  .8,   0.,    .028, .050,  0.,   .26,  0.),
    (1.58,  .75,  0.,    0.,   .050,  0.,   .24,  0.),
    (1.72,  .6,   0.,    0.,   .050,  .028, .20,  0.),   # ...and the right.
    (1.80,  .5,   0.,    0.,   .025,  .040, .18,  0.),
    (1.88,  .42,  0.,    0.,   0.,    .028, .16,  0.),
    (1.94,  .36,  0.,    0.,   0.,    0.,   .14,  0.),
    (2.05,  .28,  0.,    0.,   0.,    0.,   .10,  1.),   # Shakes it off.
    (2.30,  .08,  0.,    0.,   0.,    0.,   .04,  .3),
    (2.50,  0.,   0.,    0.,   0.,    0.,   0.,   0.),
)
WOBBLE, WOBBLE_PERIOD = 11., .9

# Seconds and the breath (0 out, 1 in). The chest swells from the spine and curls up a
# little; the head stays where it rests.
SLEEP_LIE = ((0.00, 0.), (1.40, 1.), (3.20, 0.))
SLEEP_SIT = ((0.00, 0.), (1.30, 1.), (3.00, 0.))
DROOP = 20.  # Degrees the head hangs forward asleep sitting up.

# Seconds, the start (units the hips bounce up), the head lifted (degrees, positive brings
# the chin toward the chest), the look to each side (degrees) and the arms out (0..1).
WAKE_LIE = (
    # time  bounce lift  look  arms
    (0.00,  0.,    0.,   0.,   0.),
    (0.10,  .045,  14.,  0.,   .35),   # A start!
    (0.22,  .010,  18.,  0.,   .25),
    (0.30,  0.,    16.,  0.,   .15),
    (0.55,  0.,    14.,  38.,  .08),   # Looks one way...
    (0.80,  0.,    14.,  38.,  .05),
    (1.05,  0.,    14., -38.,  .05),   # ...and the other.
    (1.28,  0.,    14., -38.,  .03),
    (1.45,  0.,    6.,   0.,   0.),
    (1.60,  0.,    0.,   0.,   0.),
)

# Seconds, the droop (0..1), the start (0..1), the look to each side (degrees) and the arms
# out (0..1).
WAKE_SIT = (
    # time  droop jolt  look  arms
    (0.00,  1.,   0.,   0.,   0.),
    (0.10,  0.,   1.,   0.,   .30),   # A start!
    (0.24,  0.,   .6,   0.,   .20),
    (0.36,  0.,   .2,   0.,   .10),
    (0.58,  0.,   0.,   38.,  .04),   # Looks one way...
    (0.82,  0.,   0.,   38.,  .02),
    (1.04,  0.,   0.,  -38.,  .02),   # ...and the other.
    (1.24,  0.,   0.,  -20.,  0.),
    (1.40,  0.,   0.,   0.,   0.),
)


def pat(rig, keys, amount):
    """Lift both hands off the belly by turning the forearms up, `amount` of PAT."""
    if amount <= 0:
        return
    for side in 'LR':
        forearm = rig.world(keys, f'forearm.{side}')
        along = rig.world(keys, f'hand.{side}').translation - forearm.translation
        axis = along.cross(Vector((0., 1., 0.))).normalized()
        rig.turn(keys, f'forearm.{side}', Quaternion(axis, math.radians(PAT * amount)))


class Floor:
    """The body's skinned points for one pose, to keep it on the floor."""

    def __init__(self, doc, blob, rig, step=1):
        positions, joints, weights, binds = RIG['body_mesh'](doc, blob)
        self.doc, self.blob, self.rig, self.binds = doc, blob, rig, binds
        self.mesh = positions[::step], joints[::step], weights[::step]
        self.level = self.lowest({})

    def lowest(self, keys):
        positions, joints, weights = self.mesh
        points = RIG['skin_points'](self.doc, self.blob, self.rig, keys, joints, positions, weights, self.binds)
        return min(p.y for p in points)

    def ground(self, keys, clearance=0.):
        """Shift the hips so the lowest point rests `clearance` above idle's floor."""
        rise = self.level + clearance - self.lowest(keys)
        node = self.rig.index('hips')
        x, y, z = keys.get((node, 'translation'), self.rig.base[node, 'translation'])
        parent = self.rig.world(keys, self.rig.parents[node]).to_quaternion()
        local = parent.inverted() @ Vector((0., rise, 0.))
        keys[node, 'translation'] = (x + local.x, y + local.y, z + local.z)


class Idle:
    """The fidgets' idle pose helpers, with the lie clip for the tickle."""

    def __init__(self, doc, blob):
        self.pose = FIDGETS['Pose'](doc, blob)
        self.rig = self.pose.rig
        self.lie = LIE['Clip'](doc, blob, 'lie')
        self.floor = Floor(doc, blob, self.rig)


def startle(idle, row):
    _, back, up, lean, look, turn, feet, arms = row
    pose, keys = idle.pose, {}
    pose.hips(keys, back, up)
    pose.feet(keys, (0., feet, 0.), (0., feet, 0.))
    pose.bend(keys, lean=lean, look=look, turn=turn)
    pose.arms_out(keys, arms)
    return keys


def nuzzle(idle, row):
    _, lean, roll, look, turn, tilt, heel, pats = row
    pose, keys = idle.pose, {}
    body = pose.body
    body.move_hips(keys, body.heel_rise(heel))
    body.keep_feet(keys, heel)
    pose.bend(keys, lean=lean, roll=roll, look=look, turn=turn, tilt=tilt)
    pat(idle.rig, keys, pats)
    return keys


def tickle(idle, row):
    t, lie, roll, kick, giggle = row
    rig = idle.rig
    keys = {}
    if lie > 0:
        keys = {key: idle.lie.value(key, lie * LIE_DOWN) for key in rig.tracks}
    if roll > 0:
        # Roll about the body's long axis, through the middle of the back.
        angle = math.radians(ROLL * roll * math.sin(math.tau * (t - 1.15) / ROLL_PERIOD))
        hips = rig.world(keys, 'hips')
        pivot = Matrix.Translation(Vector((hips.translation.x, hips.translation.y, 0.)))
        turned = pivot @ Matrix.Rotation(angle, 4, 'Z') @ pivot.inverted() @ hips
        node = rig.index('hips')
        local = rig.world(keys, rig.parents[node]).inverted() @ turned
        translation, rotation, _ = local.decompose()
        keys[node, 'translation'] = tuple(translation)
        keys[node, 'rotation'] = quat_xyzw(rotation.normalized())
    for side, offset in (('L', 0.), ('R', math.pi)):
        swing = KICK * kick * math.sin(math.tau * KICK_RATE * t + offset)
        if swing:
            rig.turn(keys, f'thigh.{side}', Quaternion((1., 0., 0.), math.radians(swing)))
    if giggle > 0:
        shake = math.sin(math.tau * GIGGLE_RATE * t)
        rig.turn(keys, 'spine', angles(-3. * giggle * (1. - lie), 0., 4. * giggle * shake))
        rig.turn(keys, 'head', angles(0., 0., 7. * giggle * shake))
    if lie > 0:
        # A little clear of the floor, so the thinned keys don't dip into it in between.
        idle.floor.ground(keys, CLEARANCE * min(1., lie / .5))
    return keys


def dizzy(idle, row):
    t, wobble, left_back, left_up, right_back, right_up, arms, shake = row
    pose, keys = idle.pose, {}
    phase = math.tau * t / WOBBLE_PERIOD
    pose.hips(keys, back=.010 * wobble * math.sin(phase), side=.022 * wobble * math.cos(phase))
    pose.feet(keys, (left_back, left_up, 0.), (right_back, right_up, 0.))
    sway = WOBBLE * wobble
    turn = 16. * shake * math.sin(math.tau * (t - 2.05) / .26)
    pose.bend(keys, lean=sway * math.sin(phase), roll=sway * math.cos(phase),
              look=13. * wobble * math.sin(phase + .9), turn=turn,
              tilt=18. * wobble * math.cos(phase + .9))
    pose.arms_out(keys, arms)
    return keys


class Rest:
    """A clip's last key as the base pose, for clips that start and end lying or sitting.
    Turns can be given in the body's own axes, which lying down tips back from idle's."""

    def __init__(self, doc, blob, clip):
        self.rig = rig = Rig(doc, blob, clip, last=True)
        self.idle_spine = Rig(doc, blob, 'idle').world({}, 'spine').to_quaternion()
        self.hips = rig.index('hips')
        self.floor = Floor(doc, blob, rig)

    def frame(self, keys):
        return self.rig.world(keys, 'spine').to_quaternion() @ self.idle_spine.inverted()

    def turn(self, keys, joint, pitch=0., yaw=0., roll=0.):
        """Turn a joint about its own position, in the body's axes."""
        frame = self.frame(keys)
        self.rig.turn(keys, joint, frame @ angles(pitch, yaw, roll) @ frame.inverted())

    def lift(self, keys, rise):
        x, y, z = keys.get((self.hips, 'translation'), self.rig.base[self.hips, 'translation'])
        parent = self.rig.world(keys, self.rig.parents[self.hips]).to_quaternion()
        local = parent.inverted() @ Vector((0., rise, 0.))
        keys[self.hips, 'translation'] = (x + local.x, y + local.y, z + local.z)

    def swell(self, keys, amount):
        keys[self.rig.index('spine'), 'scale'] = (1. + amount,) * 3

    def arms_out(self, keys, amount):
        frame = self.frame(keys)
        for side, sign in (('L', 1.), ('R', -1.)):
            self.rig.turn(keys, f'upper_arm.{side}',
                          Quaternion(frame @ Vector((0., 0., 1.)), math.radians(sign * ARMS_OUT * amount)))


def sleep_lie(rest, row):
    _, breath = row
    keys = {}
    rest.swell(keys, .045 * breath)
    rest.turn(keys, 'spine', pitch=4.5 * breath)
    rest.turn(keys, 'head', pitch=-3. * breath)
    rest.lift(keys, .009 * breath)
    return keys


def drooped(rest, keys, droop):
    if droop:
        rest.turn(keys, 'spine', pitch=4. * droop)
        rest.turn(keys, 'head', pitch=DROOP * droop)


def sleep_sit(rest, row):
    _, breath = row
    keys = {}
    rest.swell(keys, .04 * breath)
    rest.turn(keys, 'spine', pitch=-3. * breath)
    drooped(rest, keys, 1.)
    rest.turn(keys, 'head', pitch=-6. * breath)
    return keys


def wake_lie(rest, row):
    _, bounce, lift, look, arms = row
    keys = {}
    rest.lift(keys, bounce)
    rest.arms_out(keys, arms)
    rest.turn(keys, 'head', pitch=lift, yaw=look)
    return keys


def wake_sit(rest, row):
    _, droop, jolt, look, arms = row
    keys = {}
    rest.lift(keys, .02 * jolt)
    rest.turn(keys, 'spine', pitch=-6. * jolt)
    drooped(rest, keys, droop)
    rest.arms_out(keys, arms)
    rest.turn(keys, 'head', pitch=-12. * jolt, yaw=look)
    return keys


# Name, base pose, table, builder, and which ends are the base pose: both, the last only,
# or a loop that closes on its own first key.
CLIPS = (
    ('startle', 'idle', STARTLE, startle, 'both'),
    ('nuzzle', 'idle', NUZZLE, nuzzle, 'both'),
    ('tickle', 'idle', TICKLE, tickle, 'both'),
    ('dizzy', 'idle', DIZZY, dizzy, 'both'),
    ('sleep-lie', 'lie', SLEEP_LIE, sleep_lie, 'both'),
    ('sleep-sit', 'sit', SLEEP_SIT, sleep_sit, 'loop'),
    ('wake-lie', 'lie', WAKE_LIE, wake_lie, 'both'),
    ('wake-sit', 'sit', WAKE_SIT, wake_sit, 'last'),
)
NAMES = {name for name, *_ in CLIPS}


def rows_for(source, rig, table, build, ends):
    beats = list(hermite(table, FIDGETS['RATE']))
    poses = [build(source, beat) for beat in beats]
    if ends == 'both':
        poses[0], poses[-1] = {}, {}
    elif ends == 'last':
        poses[-1] = {}
    else:
        poses[-1] = dict(poses[0])
    frames = FIDGETS['REACTIONS']['tracks'](rig, poses)
    moving = {}
    for key, rows in frames.items():
        base = rig.base[key]
        if any(max(abs(a - b) for a, b in zip(row, base)) > 1e-6 for row in rows):
            moving[key] = rows
    return beats, moving


def thin(times, rows, path, limit):
    """Drop keys from one track, cheapest first, while LINEAR interpolation stays within
    `limit(j)` of every sample j (degrees for rotations, model units otherwise). Returns
    the kept indices; the first and last always stay."""
    mix, miss = FIDGETS['mix'], FIDGETS['miss']
    kept = list(range(len(times)))

    def cost(at):
        a, b = kept[at - 1], kept[at + 1]
        worst = 0.
        for j in range(a + 1, b):
            u = (times[j] - times[a]) / (times[b] - times[a])
            worst = max(worst, miss(mix(rows[a], rows[b], u, path), rows[j], path) / limit(j))
        return worst

    costs = [None] + [cost(at) for at in range(1, len(kept) - 1)] + [None]
    while len(kept) > 2:
        at = min(range(1, len(kept) - 1), key=lambda i: costs[i])
        if costs[at] > 1:
            break
        del kept[at], costs[at]
        for i in (at - 1, at):
            if 0 < i < len(kept) - 1:
                costs[i] = cost(i)
    return kept


def thin_tracks(rig, beats, moving, loose):
    """Each moving track thinned on its own: the legs to LEG_TOLERANCE (LOOSE at the
    samples where `loose` says nothing is planted), other rotations and translations to
    the fidgets' tolerances. Returns key -> (times, rows)."""
    times = [beat[0] for beat in beats]
    tracks = {}
    for key, rows in moving.items():
        base = FIDGETS['tolerance'](rig, key)
        legs = base == FIDGETS['LEG_TOLERANCE']
        kept = thin(times, rows, key[1], lambda j: LOOSE if legs and loose[j] else base)
        tracks[key] = [times[i] for i in kept], [rows[i] for i in kept]
    return tracks


def sample(track, time, path):
    times, rows = track
    if time <= times[0]:
        return rows[0]
    for i in range(1, len(times)):
        if time <= times[i] + 1e-9:
            u = (time - times[i - 1]) / (times[i] - times[i - 1])
            value = FIDGETS['mix'](rows[i - 1], rows[i], u, path)
            return quat_xyzw(value) if path == 'rotation' else tuple(value)
    return rows[-1]


def played(beats, tracks):
    """Every sample's pose as the app plays the thinned tracks."""
    return [{key: sample(track, beat[0], key[1]) for key, track in tracks.items()} for beat in beats]


def write_clip(writer, name, rig, tracks):
    """A clip whose moving tracks keep their own key times; every other track of the rig
    holds its base value in a shared one-key accessor."""
    doc = writer.doc
    require(all(a['name'] != name for a in doc['animations']), f'{name} already exists')
    fixed = writer.accessor([(0.,)], 'SCALAR', bounds=True)
    inputs = {}
    clip = {'name': name, 'channels': [], 'samplers': []}
    for key, target in rig.tracks.items():
        if key in tracks:
            times, rows = tracks[key]
            if tuple(times) not in inputs:
                inputs[tuple(times)] = writer.accessor([(t,) for t in times], 'SCALAR', bounds=True)
            time = inputs[tuple(times)]
        else:
            time, rows = fixed, [rig.base[key]]
        kind = 'VEC4' if target['path'] == 'rotation' else 'VEC3'
        clip['channels'].append({'sampler': len(clip['samplers']), 'target': target})
        clip['samplers'].append({'input': time, 'output': writer.accessor(rows, kind), 'interpolation': 'LINEAR'})
    doc['animations'].append(clip)


def without(doc):
    return dict(doc, animations=[clip for clip in doc['animations'] if clip['name'] not in NAMES])


def rework(data):
    doc, blob = GLB['load_glb'](data)
    before = GLB['load_glb'](data)
    sources = {'idle': Idle(doc, blob), 'lie': Rest(doc, blob, 'lie'), 'sit': Rest(doc, blob, 'sit')}
    names = [clip['name'] for clip in doc['animations']]
    order = names + [name for name, *_ in CLIPS if name not in names]
    doc['animations'] = [clip for clip in doc['animations'] if clip['name'] not in NAMES]
    writer = SHOWS['SharedWriter'](doc, blob)
    report = []
    for name, base, table, build, ends in CLIPS:
        source = sources[base]
        rig = source.rig
        beats, moving = rows_for(source, rig, table, build, ends)
        loose = [build is tickle and beat[1] > .5 for beat in beats]
        tracks = thin_tracks(rig, beats, moving, loose)
        poses = played(beats, tracks)
        if base == 'idle':
            # The soles only stay put while standing; a flop onto the back carries them.
            standing = [keys for keys, beat in zip(poses, beats) if build is not tickle or beat[1] == 0]
            slip, _ = FIDGETS['sole_check'](source.pose, doc, blob, standing)
        else:
            slip = 0.
        lowest = min(source.floor.lowest(keys) for keys in poses) - source.floor.level
        require(slip < .5 and lowest * POINTS > -.5,
                f'{name}: soles slip {slip:.3f} pt, lowest {lowest * POINTS:.3f} pt')
        all_tracks = dict(rig.tracks)
        rig.tracks = {key: target for key, target in all_tracks.items()
                      if key in tracks or not FIDGETS['at_rest'](doc, rig, key)}
        write_clip(writer, name, rig, tracks)
        rig.tracks = all_tracks
        keys = sum(len(times) for times, _ in tracks.values())
        report.append((name, beats[-1][0], keys, len(moving), slip, lowest * POINTS))
    clips = {clip['name']: clip for clip in doc['animations']}
    doc['animations'] = [clips[name] for name in order]
    packed = SHOWS['compact'](doc, writer.blob)
    SHOWS['check_kept']((without(before[0]), before[1]), (without(doc), packed), set())
    output = GLB['dump_glb'](doc, packed)
    require(len(output) <= 2_000_000, f'GLB exceeds 2 MB ({len(output)} bytes)')
    counted, sizes = set(), {}
    for clip in doc['animations']:
        sizes[clip['name']] = SHOWS['clip_bytes'](doc, clip, counted)
    for name, seconds, keys, tracks, slip, lowest in report:
        clip = clips[name]
        added = sizes[name] + sum(len(str(part)) for part in (clip['channels'], clip['samplers']))
        print(f'{name:10s} {seconds:4.2f} s {keys:4d} keys in {tracks:2d} moving tracks '
              f'{len(clip["channels"]):2d} channels ~{added:6d} bytes; '
              f'soles slip {slip:.3f} pt, lowest {lowest:+.3f} pt')
        require(added <= BUDGET, f'{name} adds about {added} bytes')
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
