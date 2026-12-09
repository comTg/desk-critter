#!/usr/bin/env python3
"""Add Naiwa's M20 idle fidgets to the shipped GLB, in place:

    blender -b --factory-startup --python-exit-code 1 --python tools/add-naiwa-fidgets.py -- source.glb output.glb

    sneeze         two breaths in, then a sneeze that hops it back half a step; a head
                   shake, and two little steps back into place
    scratch-belly  one hand scratches the belly while it looks down at it
    yawn           head back, a hand up to cover the mouth, then a shiver
    wiggle-toes    looks down at its feet and lifts the toes of each in turn
    stomp          two impatient stomps on the spot and a huff
    hiccup         the belly jolts the whole body up off the floor; it freezes, puzzled
    scratch-head   a hand scratches the back of the head, the head tilted

Every clip starts and ends on idle's first key. A sole only moves while it is off the
floor: the stomps lift each foot straight up, the toes turn up about the heel, and the
sneeze's hop and steps leave the floor before they travel. Clips with these names in the
source are replaced where they are; the others are appended. Tracks that stay at a node's
rest transform are left out, so the clip costs only what moves. Everything else in the
GLB must decode to the same bytes, as in tools/rework-naiwa-shows.py. Edit the tables and
rerun on the shipped GLB; pet.toml lists the clips under `fidgets`.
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
REACTIONS = runpy.run_path(str(TOOLS / 'add-naiwa-reactions.py'))
GLB = RIG['GLB']
require, hermite, angles, plant = RIG['require'], RIG['hermite'], RIG['angles'], RIG['plant']

RATE = 60  # Poses per second sampled from the tables, plus every beat.
# Keys are then dropped wherever LINEAR interpolation stays this close to the samples:
# degrees for the legs (so planted soles hold still), for other rotations, and model
# units for translation.
LEG_TOLERANCE, TOLERANCE, MOVE_TOLERANCE = .3, .8, .002
BUDGET = 15_000  # Bytes a clip may add to the GLB.
POINTS = 140 / 2.18  # Points per model unit at the medium size, for the printed checks.

# Seconds, then hips back and up (model units), spine lean and head pitch (degrees,
# positive leans forward and looks down), head yaw, each foot back and up (units), and the
# arms flung out (0 on the belly). Breathe in twice, sneeze and hop back, shake the head,
# then step back in, left foot and right. A foot lifts before it travels and lands after.
SNEEZE = (
    # time  back   up     lean  look  turn  l.back l.up  r.back r.up  arms
    (0.00,  0.,    0.,    0.,   0.,   0.,   0.,   0.,   0.,   0.,   0.),
    (0.30,  .008,  .004, -4.,  -12.,  0.,   0.,   0.,   0.,   0.,   .12),   # Ah...
    (0.48,  .004,  .002, -2.,  -6.,   0.,   0.,   0.,   0.,   0.,   .05),
    (0.82,  .014,  .008, -8.,  -22.,  0.,   0.,   0.,   0.,   0.,   .24),   # ...ah...
    (1.04,  .016,  .010, -9.,  -26.,  0.,   0.,   0.,   0.,   0.,   .26),
    (1.12,  .020,  .046,  10.,  22.,  0.,   0.,   .032, 0.,   .032, .50),   # ...choo! Off the floor.
    (1.22,  .075,  .064,  9.,   20.,  0.,   .060, .048, .060, .048, .40),
    (1.32,  .130,  .036,  7.,   16.,  0.,   .130, .024, .130, .024, .26),
    (1.38,  .130, -.004,  6.,   13.,  0.,   .130, 0.,   .130, 0.,   .16),   # Half a step back.
    (1.48,  .130, -.024,  4.,   9.,   0.,   .130, 0.,   .130, 0.,   .08),
    (1.62,  .128, -.006,  3.,   7.,   12.,  .130, 0.,   .130, 0.,   .04),   # Shakes it off.
    (1.76,  .128,  0.,    3.,   7.,  -12.,  .130, 0.,   .130, 0.,   .04),
    (1.86,  .126,  0.,    2.,   5.,   3.,   .130, 0.,   .130, 0.,   .02),
    (1.92,  .122,  .006,  1.,   3.,   0.,   .130, .022, .130, 0.,   0.),    # Left foot up...
    (2.00,  .098,  .010,  1.,   2.,   0.,   .065, .040, .130, 0.,   0.),
    (2.08,  .070,  .006,  0.,   1.,   0.,   0.,   .022, .130, 0.,   0.),
    (2.13,  .066,  0.,    0.,   1.,   0.,   0.,   0.,   .130, 0.,   0.),    # ...down.
    (2.19,  .058,  .006,  0.,   0.,   0.,   0.,   0.,   .130, .022, 0.),    # Right foot up...
    (2.27,  .032,  .010,  0.,   0.,   0.,   0.,   0.,   .065, .040, 0.),
    (2.35,  .004,  .006,  0.,   0.,   0.,   0.,   0.,   0.,   .022, 0.),
    (2.40,  0.,    0.,    0.,   0.,   0.,   0.,   0.,   0.,   0.,   0.),    # ...down.
)

# Seconds, the right hand from its idle spot to the scratching spot (0..1), the stroke
# across the belly (-1..1), spine lean and roll, head pitch and yaw (degrees).
SCRATCH_BELLY = (
    # time  reach stroke lean  roll  look  turn
    (0.00,  0.,   0.,    0.,   0.,   0.,   0.),
    (0.28,  .70,  .4,    3.,  -1.,   14., -8.),
    (0.44,  1.,   1.,    5.,  -1.,   22., -12.),
    (0.56,  1.,  -1.,    5.,  -5.,   23., -12.),   # Scratch...
    (0.68,  1.,   1.,    5.,  -1.,   23., -12.),
    (0.80,  1.,  -1.,    5.,  -5.,   23., -12.),
    (0.92,  1.,   1.,    5.,  -1.,   23., -12.),
    (1.04,  1.,  -1.,    5.,  -5.,   23., -12.),
    (1.16,  1.,   1.,    5.,  -1.,   23., -12.),
    (1.28,  1.,  -1.,    5.,  -5.,   23., -12.),
    (1.42,  1.,   .2,    4.,  -2.,   20., -10.),   # ...ahh, that's the spot.
    (1.66,  1.,   0.,    1.,   0.,   4.,  -3.),
    (1.94,  .40,  0.,    0.,   0.,   0.,   0.),
    (2.20,  0.,   0.,    0.,   0.,   0.,   0.),
)

# Seconds, the left hand up to the mouth (0..1), spine lean, head pitch, head roll
# (degrees) and the other arm out (0..1). Head back, hand over the mouth for a long
# yawn, then head forward again and a little shiver.
YAWN = (
    # time  hand  lean  look  tilt  arm
    (0.00,  0.,   0.,   0.,   0.,   0.),
    (0.40,  .50, -3.,  -12.,  0.,   .08),
    (0.75,  1.,  -6.,  -24.,  3.,   .16),   # Hand over the mouth...
    (1.10,  1.,  -7.,  -27.,  5.,   .18),
    (1.45,  1.,  -6.,  -25.,  3.,   .16),
    (1.75,  .45, -2.,  -8.,   0.,   .06),   # ...and down.
    (1.98,  0.,   0.,   2.,   0.,   0.),
    (2.10,  0.,   0.,   1.,   4.,   0.),    # Shiver.
    (2.20,  0.,   0.,   1.,  -4.,   0.),
    (2.30,  0.,   0.,   0.,   2.,   0.),
    (2.48,  0.,   0.,   0.,   0.,   0.),
)

# Seconds, spine lean, head pitch and roll (degrees), and each foot's toes up about its
# heel (degrees). Look down at the feet, wiggle one set of toes, then the other, then
# both, and look back up.
WIGGLE_TOES = (
    # time  lean  look  tilt  toe.L toe.R
    (0.00,  0.,   0.,   0.,   0.,   0.),
    (0.36,  5.,   22.,  4.,   0.,   0.),
    (0.52,  6.,   26.,  6.,   0.,   0.),
    (0.66,  6.,   26.,  6.,   26.,  0.),    # Left...
    (0.80,  6.,   26.,  6.,   0.,   0.),
    (0.94,  6.,   26.,  6.,   0.,   26.),   # ...right...
    (1.08,  6.,   26.,  6.,   0.,   0.),
    (1.22,  6.,   26.,  6.,   26.,  0.),    # ...left...
    (1.36,  6.,   26.,  6.,   0.,   0.),
    (1.50,  6.,   26.,  6.,   0.,   26.),   # ...right...
    (1.64,  6.,   26.,  6.,   0.,   0.),
    (1.80,  6.,   24.,  2.,   22.,  22.),   # ...both.
    (1.96,  5.,   22.,  0.,   0.,   0.),
    (2.24,  1.,   4.,   0.,   0.,   0.),
    (2.40,  0.,   0.,   0.,   0.,   0.),
)

# Seconds, hips to the left and up (units), spine lean, head pitch and yaw (degrees),
# each foot up (units) and the arms out (0..1). Lean onto one foot and stomp the other,
# then the other way, then a huff with the head turned away.
STOMP = (
    # time  side   up     lean  look  turn  l.up  r.up  arms
    (0.00,  0.,    0.,    0.,   0.,   0.,   0.,   0.,   0.),
    (0.24, -.040,  0.,    5.,   8.,  -4.,   0.,   0.,   .10),
    (0.42, -.050,  .010,  6.,   6.,  -4.,   .110, 0.,   .14),   # Left foot up...
    (0.50, -.048,  0.,    7.,   10., -4.,   .040, 0.,   .16),
    (0.54, -.044, -.030,  8.,   15., -4.,   0.,   0.,   .22),   # ...stomp!
    (0.70, -.010, -.006,  6.,   9.,   0.,   0.,   0.,   .12),
    (0.86,  .040,  0.,    5.,   8.,   4.,   0.,   0.,   .10),
    (1.02,  .050,  .010,  6.,   6.,   4.,   0.,   .110, .14),   # Right foot up...
    (1.10,  .048,  0.,    7.,   10.,  4.,   0.,   .040, .16),
    (1.14,  .044, -.030,  8.,   15.,  4.,   0.,   0.,   .22),   # ...stomp!
    (1.30,  .010, -.006,  4.,   8.,   0.,   0.,   0.,   .12),
    (1.50,  0.,    .012, -4.,  -8.,   16.,  0.,   0.,   .06),   # Hmph.
    (1.74,  0.,    .006, -3.,  -6.,   18.,  0.,   0.,   .04),
    (2.02,  0.,    0.,    0.,   0.,   0.,   0.,   0.,   0.),
)

# Seconds, hips forward and up (units), spine lean, head pitch and roll (degrees), both
# feet up (units) and the arms out (0..1). The belly jolts the body up off the floor; it
# lands, looks down at the belly, frozen, then lets it go.
HICCUP = (
    # time  ahead  up     lean  look  tilt  feet  arms
    (0.00,  0.,    0.,    0.,   0.,   0.,   0.,   0.),
    (0.16,  0.,   -.010,  2.,   2.,   0.,   0.,   0.),
    (0.24,  .024,  .080, -9.,  -14.,  0.,   .064, .50),   # Hic!
    (0.34,  .018,  .046, -6.,  -9.,   0.,   .030, .38),
    (0.42,  .012, -.008, -3.,   0.,   0.,   0.,   .28),
    (0.62,  .008,  0.,    3.,   18.,  6.,   0.,   .26),   # Frozen, looking at the belly...
    (1.10,  .008,  0.,    3.,   19.,  8.,   0.,   .26),
    (1.24,  .008,  0.,    3.,   15.,  10.,  0.,   .24),
    (1.50,  0.,    0.,    1.,   4.,   2.,   0.,   .06),   # ...and lets it go.
    (1.78,  0.,    0.,    0.,   0.,   0.,   0.,   0.),
)

# Seconds, the right hand up to the back of the head (0..1), the stroke up and down
# (-1..1), head pitch, yaw and roll, spine roll (degrees). A sheepish scratch with the
# head tilted toward the hand.
SCRATCH_HEAD = (
    # time  reach stroke look  turn  tilt  roll
    (0.00,  0.,   0.,    0.,   0.,   0.,   0.),
    (0.34,  .55,  0.,    4.,  -4.,  -6.,   1.),
    (0.58,  1.,   .8,    8.,  -6.,  -12.,  2.),
    (0.72,  1.,  -.8,    9.,  -6.,  -13.,  2.),   # Scratch...
    (0.86,  1.,   .8,    9.,  -6.,  -14.,  2.),
    (1.00,  1.,  -.8,    9.,  -6.,  -13.,  2.),
    (1.14,  1.,   .8,    9.,  -6.,  -14.,  2.),
    (1.28,  1.,  -.8,    9.,  -6.,  -13.,  2.),
    (1.44,  1.,   0.,    8.,  -5.,  -12.,  2.),   # ...hm.
    (1.70,  .50,  0.,    4.,  -2.,  -5.,   1.),
    (1.98,  .10,  0.,    0.,   0.,   0.,   0.),
    (2.24,  0.,   0.,    0.,   0.,   0.,   0.),
)

# Where the hand joints go, in idle's desktop axes, carried along as the spine and head
# turn. Each hand reaches in from its joint toward the body's middle, so these sit off
# center: the gesture lands on the front of the belly or face, seen from either side.
BELLY_SPOT = Vector((-.22, 1.07, .585))    # Right hand, fingers to the middle of the belly.
STROKE = Vector((0., .075, -.010))         # Half a scratching stroke.
SCRATCH_FLEX = 18.                         # Degrees the hand rocks with each stroke.
MOUTH = Vector((.12, 1.80, .41))           # Left hand, over the mouth.
NAPE = Vector((-.22, 2.04, -.10))          # Right hand, on top of the head toward the back.
NAPE_STROKE = Vector((0., .012, .045))
# The right hand's turn from its idle pose on the belly to lying on the head, palm down.
ON_HEAD = Quaternion((0., 0., 1.), math.radians(25.)) @ Quaternion((1., 0., 0.), math.radians(-75.))
ARMS_OUT = 70.  # Degrees each arm swings out at an arms value of 1.


class Pose:
    """Idle's first key, with each foot planted, turned or lifted on its own."""

    def __init__(self, doc, blob):
        self.body = body = REACTIONS['Body'](doc, blob)
        self.rig = rig = body.rig
        self.idle = {name: rig.world({}, name) for name in ('spine', 'head', 'hand.L', 'hand.R')}
        positions, joints, weights, binds = RIG['body_mesh'](doc, blob)
        points = RIG['skin_points'](doc, blob, rig, {}, joints, positions, weights, binds)
        skin = doc['skins'][0]['joints']
        self.heels = {}
        for side in 'LR':
            foot = skin.index(rig.index(f'foot.{side}'))
            sole = [p for p, j, w in zip(points, joints, weights)
                    if j[max(range(4), key=lambda k: w[k])] == foot and p.y < .03]
            self.heels[side] = Vector((body.feet[side].translation.x, min(p.y for p in sole),
                                       min(p.z for p in sole)))
        self.soles = [(p, j, w, x) for x, p, j, w in zip(positions, points, joints, weights) if p.y < .006]
        self.binds = binds

    def hips(self, keys, back=0., up=0., side=0.):
        self.body.move_hips(keys, Vector((side, up, -back)))

    def feet(self, keys, left=(0., 0., 0.), right=(0., 0., 0.)):
        """Each foot `back` units behind and `up` above its idle place, its toes turned
        up `toe` degrees about the heel."""
        for side, (back, up, toe) in (('L', left), ('R', right)):
            foot = self.body.feet[side]
            turn = Quaternion((1., 0., 0.), math.radians(-toe))
            heel = self.heels[side]
            ankle = heel + turn @ (foot.translation - heel) + Vector((0., up, -back))
            plant(self.rig, keys, side, ankle, turn @ foot.to_quaternion())

    def bend(self, keys, lean=0., roll=0., look=0., turn=0., tilt=0.):
        self.rig.turn(keys, 'spine', angles(lean, 0., roll))
        self.rig.turn(keys, 'head', angles(look, turn, tilt))

    def carried(self, keys, joint, point):
        """A point given in idle's desktop axes, moved along with `joint`."""
        now, idle = self.rig.world(keys, joint), self.idle[joint]
        turn = now.to_quaternion() @ idle.to_quaternion().inverted()
        return now.translation + turn @ (point - idle.translation)

    def arm(self, keys, side, goal, strength, pole, follow=.6):
        REACTIONS['arm'](self.rig, keys, side, goal, strength, pole, follow)

    def place_hand(self, keys, side, goal, strength, pole, follow, joint, turn=Quaternion()):
        """Reach a hand toward `goal`, turning it toward its idle pose (times `turn`) as
        carried along with `joint`, by `strength`."""
        if strength <= 0:
            return
        rig, name = self.rig, f'hand.{side}'
        carry = rig.world(keys, joint).to_quaternion() @ self.idle[joint].to_quaternion().inverted()
        wanted = carry @ turn @ self.idle[name].to_quaternion()
        hand = rig.world(keys, name).to_quaternion().slerp(wanted, strength)
        RIG['reach'](rig, keys, side, Matrix.Translation(goal), strength, pole=pole, follow=follow, hand=hand)

    def arms_out(self, keys, amount, sides='LR'):
        """Swing the arms out from the shoulders, `amount` of ARMS_OUT degrees, the
        forearms and hands carried along."""
        spine = self.rig.world(keys, 'spine').to_quaternion() @ self.idle['spine'].to_quaternion().inverted()
        for side in sides:
            sign = 1. if side == 'L' else -1.
            self.rig.turn(keys, f'upper_arm.{side}', Quaternion(spine @ Vector((0., 0., 1.)),
                                                                math.radians(sign * ARMS_OUT * amount)))


def sneeze(pose, row):
    _, back, up, lean, look, turn, left_back, left_up, right_back, right_up, arms = row
    keys = {}
    pose.hips(keys, back, up)
    pose.feet(keys, (left_back, left_up, 0.), (right_back, right_up, 0.))
    pose.bend(keys, lean=lean, look=look, turn=turn)
    pose.arms_out(keys, arms)
    return keys


def scratch_belly(pose, row):
    _, reach, stroke, lean, roll, look, turn = row
    keys = {}
    pose.bend(keys, lean=lean, roll=roll, look=look, turn=turn)
    spot = pose.carried(keys, 'spine', BELLY_SPOT + STROKE * stroke)
    flex = Quaternion((1., 0., 0.), math.radians(SCRATCH_FLEX * stroke))
    pose.place_hand(keys, 'R', spot, reach, Vector((-.9, -.4, -.1)), .6, 'spine', flex)
    return keys


def yawn(pose, row):
    _, hand, lean, look, tilt, other = row
    keys = {}
    pose.bend(keys, lean=lean, look=look, tilt=tilt)
    pose.place_hand(keys, 'L', pose.carried(keys, 'head', MOUTH), hand, Vector((.9, -.7, .1)), .5, 'head')
    pose.arms_out(keys, other, 'R')
    return keys


def wiggle_toes(pose, row):
    _, lean, look, tilt, left, right = row
    keys = {}
    pose.feet(keys, (0., 0., left), (0., 0., right))
    pose.bend(keys, lean=lean, look=look, tilt=tilt)
    return keys


def stomp(pose, row):
    _, side, up, lean, look, turn, left_up, right_up, arms = row
    keys = {}
    pose.hips(keys, up=up, side=side)
    pose.feet(keys, (0., left_up, 0.), (0., right_up, 0.))
    pose.bend(keys, lean=lean, look=look, turn=turn)
    pose.arms_out(keys, arms)
    return keys


def hiccup(pose, row):
    _, ahead, up, lean, look, tilt, feet, arms = row
    keys = {}
    pose.hips(keys, -ahead, up)
    pose.feet(keys, (0., feet, 0.), (0., feet, 0.))
    pose.bend(keys, lean=lean, look=look, tilt=tilt)
    pose.arms_out(keys, arms)
    return keys


def scratch_head(pose, row):
    _, reach, stroke, look, turn, tilt, roll = row
    keys = {}
    pose.bend(keys, roll=roll, look=look, turn=turn, tilt=tilt)
    goal = pose.carried(keys, 'head', NAPE + NAPE_STROKE * stroke)
    pose.place_hand(keys, 'R', goal, reach, Vector((-1., .3, -.3)), .7, 'head', ON_HEAD)
    return keys


FIDGETS = {
    'sneeze': (SNEEZE, sneeze),
    'scratch-belly': (SCRATCH_BELLY, scratch_belly),
    'yawn': (YAWN, yawn),
    'wiggle-toes': (WIGGLE_TOES, wiggle_toes),
    'stomp': (STOMP, stomp),
    'hiccup': (HICCUP, hiccup),
    'scratch-head': (SCRATCH_HEAD, scratch_head),
}


def rows_for(pose, table, build):
    """Beats sampled from the table and one row per beat for every track that moves.
    The first and last rows are idle's first key exactly."""
    rig = pose.rig
    beats = list(hermite(table, RATE))
    poses = [build(pose, beat) for beat in beats]
    poses[0], poses[-1] = {}, {}
    frames = REACTIONS['tracks'](rig, poses)
    moving = {}
    for key, rows in frames.items():
        base = rig.base[key]
        if any(max(abs(a - b) for a, b in zip(row, base)) > 1e-6 for row in rows):
            moving[key] = rows
    return beats, poses, moving


def tolerance(rig, key):
    node, path = key
    if path != 'rotation':
        return MOVE_TOLERANCE
    name = rig.nodes[node].get('name', '')
    return LEG_TOLERANCE if name.split('.')[0] in ('thigh', 'shin', 'foot') else TOLERANCE


def mix(a, b, u, path):
    if path == 'rotation':
        qa, qb = (Quaternion((r[3], r[0], r[1], r[2])) for r in (a, b))
        return qa.slerp(qb, u)
    return Vector(a).lerp(Vector(b), u)


def miss(a, b, path):
    if path == 'rotation':
        qb = Quaternion((b[3], b[0], b[1], b[2]))
        return math.degrees(a.rotation_difference(qb).angle)
    return (a - Vector(b)).length


def thin(rig, beats, moving):
    """Drop keys, one at a time and cheapest first, while every track stays within its
    tolerance of every sample. Returns the kept indices."""
    times = [beat[0] for beat in beats]
    kept = list(range(len(times)))

    def cost(at):
        """The worst error, relative to tolerance, if kept[at] were removed."""
        a, b = kept[at - 1], kept[at + 1]
        worst = 0.
        for key, rows in moving.items():
            limit = tolerance(rig, key)
            for j in range(a + 1, b):
                u = (times[j] - times[a]) / (times[b] - times[a])
                worst = max(worst, miss(mix(rows[a], rows[b], u, key[1]), rows[j], key[1]) / limit)
        return worst

    while len(kept) > 2:
        at, worst = min(((at, cost(at)) for at in range(1, len(kept) - 1)), key=lambda pair: pair[1])
        if worst > 1:
            break
        del kept[at]
    return kept


def at_rest(doc, rig, key):
    """Whether a track's base value is its node's rest transform, so it can be left out."""
    node, path = key
    rest = doc['nodes'][node].get(path, RIG['DEFAULTS'][path])
    return max(abs(a - b) for a, b in zip(rig.base[key], rest)) <= 1e-6


def sole_check(pose, doc, blob, poses):
    """The largest sideways travel of a sole point while it stays on the floor, and the
    lowest point any sole reaches, both in points at the medium size."""
    positions = [x for _, _, _, x in pose.soles]
    joints = [j for _, j, _, _ in pose.soles]
    weights = [w for _, _, w, _ in pose.soles]
    contact = .5 / POINTS
    slip, lowest = 0., 0.
    anchors = [None] * len(positions)
    for keys in poses:
        points = RIG['skin_points'](doc, blob, pose.rig, keys, joints, positions, weights, pose.binds)
        for i, point in enumerate(points):
            lowest = min(lowest, point.y)
            if point.y <= contact:
                if anchors[i] is None:
                    anchors[i] = point
                moved = point - anchors[i]
                slip = max(slip, math.hypot(moved.x, moved.z))
            else:
                anchors[i] = None
    return slip * POINTS, lowest * POINTS


def without(doc, blob):
    """The document and buffer with the fidget clips left out."""
    rest = dict(doc, animations=[clip for clip in doc['animations'] if clip['name'] not in FIDGETS])
    return rest, blob


def rework(data):
    doc, blob = GLB['load_glb'](data)
    before = GLB['load_glb'](data)
    pose = Pose(doc, blob)
    rig = pose.rig
    names = [clip['name'] for clip in doc['animations']]
    order = names + [name for name in FIDGETS if name not in names]
    doc['animations'] = [clip for clip in doc['animations'] if clip['name'] not in FIDGETS]
    writer = SHOWS['SharedWriter'](doc, blob)
    report = []
    for name, (table, build) in FIDGETS.items():
        beats, poses, moving = rows_for(pose, table, build)
        kept = thin(rig, beats, moving)
        # Check the soles as the app will play the thinned keys, at every sample time.
        times = [beat[0] for beat in beats]
        played = []
        for j, time in enumerate(times):
            b = next(i for i in kept if times[i] >= time)
            a = max(i for i in kept if times[i] <= time)
            u = 0. if a == b else (time - times[a]) / (times[b] - times[a])
            played.append({key: tuple(mix(rows[a], rows[b], u, key[1])) if key[1] != 'rotation'
                           else RIG['quat_xyzw'](mix(rows[a], rows[b], u, key[1]))
                           for key, rows in moving.items()})
        slip, lowest = sole_check(pose, doc, blob, played)
        beats = [beats[i] for i in kept]
        moving = {key: [rows[i] for i in kept] for key, rows in moving.items()}
        require(slip < .5 and lowest > -.5, f'{name}: soles slip {slip:.3f} pt, lowest {lowest:.3f} pt')
        tracks = dict(rig.tracks)
        rig.tracks = {key: target for key, target in tracks.items()
                      if key in moving or not at_rest(doc, rig, key)}
        writer.clip(name, rig, beats, moving)
        rig.tracks = tracks
        report.append((name, beats[-1][0], len(beats), len(moving), slip, lowest))
    clips = {clip['name']: clip for clip in doc['animations']}
    doc['animations'] = [clips[name] for name in order]
    packed = SHOWS['compact'](doc, writer.blob)
    # Everything but the fidgets decodes as before, in the same order.
    SHOWS['check_kept'](without(before[0], before[1]), without(doc, packed), set())
    output = GLB['dump_glb'](doc, packed)
    require(len(output) <= 2_000_000, f'GLB exceeds 2 MB ({len(output)} bytes)')
    counted = set()
    sizes = {}
    for clip in doc['animations']:
        sizes[clip['name']] = SHOWS['clip_bytes'](doc, clip, counted)
    for name, seconds, keys, tracks, slip, lowest in report:
        clip = clips[name]
        # Channel and sampler JSON is part of what a clip adds, along with its own data.
        json = sum(len(str(part)) for part in (clip['channels'], clip['samplers']))
        added = sizes[name] + json
        print(f'{name:14s} {seconds:4.2f} s {keys:3d} keys {tracks:2d} moving tracks '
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
