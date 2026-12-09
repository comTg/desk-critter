#!/usr/bin/env python3
"""Add Naiwa's M22 shows, their props and joints to the shipped GLB, in place:

    blender -b --factory-startup --python-exit-code 1 --python tools/add-naiwa-m22.py -- source.glb output.glb

    bubbles    prop:bubbles. The wand comes out, three blows, a look up after each; it
               watches the bubbles drift, then the last one sinks onto its nose and pops:
               a flinch, a rub of the nose, the wand away
    butterfly  a scene. It follows a butterfly circling its head twice, walks after it,
               swipes twice and misses, holds still with the butterfly on its head, and
               waves it goodbye. The app moves it along by src/scene.rs butterfly_distance
    jump-rope  prop:jump-rope. Two skips and a proud nod; the third catches its toes and
               it falls flat on its belly; up again, two pats on the belly as if nothing
               happened, the rope away
    sunbathe   prop:sunbathe. Sunglasses on, it lies back, lifts one foot and wiggles it
               twice, sits up and stands, glasses off, then a stretch
    hang       from the climbing pose at the top of a window's side (climb-top's first
               key): it hangs from the edge, swings its legs twice and climbs back into
               that pose; the app then goes back over the top or lets go

The wand and the rope's handles ride the hands; the rope is eight rigid pieces on new
joints jump-rope.0-7, laid each key along a curve from hand to hand through the rope's
lowest or highest point; the sunglasses ride a new joint under the head and follow the
right hand before and after they are worn. The beat times match src/scene.rs (BUBBLE_*,
BUTTERFLY_*) and the visible spans match [props] in pet.toml (VISIBLE below).

Run on the shipped GLB: clips with these names are replaced, the M22 primitives and
materials are rebuilt, and the joints are reused when present. Keys are thinned per
track as in tools/add-naiwa-interactions.py; everything else in the GLB must decode to
the same bytes.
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
FISHING = runpy.run_path(str(TOOLS / 'add-naiwa-fishing.py'))
SCENES = runpy.run_path(str(TOOLS / 'add-naiwa-scenes.py'))
FIDGETS, RIG, SHOWS, GLB, LIE = INTER['FIDGETS'], INTER['RIG'], INTER['SHOWS'], INTER['GLB'], INTER['LIE']
require, hermite, angles, reach = RIG['require'], RIG['hermite'], RIG['angles'], RIG['reach']
Rig, Mesh, quat_xyzw, float_rows = RIG['Rig'], RIG['Mesh'], RIG['quat_xyzw'], RIG['float_rows']
POINTS = FIDGETS['POINTS']
BUDGET = 60_000  # Bytes a clip may add, its prop mesh not counted.

VISIBLE = {'bubbles': (.30, 7.70), 'jump-rope': (.30, 7.20), 'sunbathe': (.30, 8.70)}
MATERIALS = {name: f'prop:{name}' for name in VISIBLE}
ROPE_PIECES = 8


def smooth(x):
    x = min(1., max(0., x))
    return x * x * (3. - 2. * x)


def blend_keys(a, b, weight, rig):
    """Track by track from pose `a` toward pose `b`."""
    if weight <= 0:
        return dict(a)
    out = dict(a)
    for key in set(a) | set(b):
        start = a.get(key, rig.base.get(key) or rig.value({}, key[0], key[1]))
        end = b.get(key, rig.base.get(key) or rig.value({}, key[0], key[1]))
        out[key] = LIE['blend'](start, end, weight, key[1])
    return out


def set_world(rig, keys, name, matrix):
    node = rig.index(name)
    local = rig.world(keys, rig.parents[node]).inverted() @ matrix
    translation, rotation, _ = local.decompose()
    keys[node, 'translation'] = tuple(translation)
    keys[node, 'rotation'] = quat_xyzw(rotation.normalized())


# ---------------------------------------------------------------------------------------
# Bubbles: a wand with a ring, held in the right fist like the fishing rod's grip.

WAND, RING, TUBE = .30, .062, .011
RIGHT_FIST, _ = FISHING['grips']()
rod_frame = FISHING['rod_frame']
NOSE = Vector((.10, 1.88, .45))  # Left hand, rubbing the front of the face.

# Seconds; the ring's center (model units); the wand's pitch above level and yaw toward the
# pet's left (degrees); the right hand on the wand (0..1); spine lean, head pitch, yaw and
# roll (degrees; positive pitch looks down); the left hand rubbing the nose (0..1); the
# flinch (0..1).
BUBBLES = (
    # time ring.x ring.y ring.z pitch yaw  hold  lean  look  turn  tilt  rub  flinch
    (0.00, -.30,  1.05,  .62,   20.,  0.,  0.,   0.,   0.,   0.,   0.,   0.,  0.),
    (0.30, -.30,  1.10,  .64,   30.,  0.,  1.,   0.,   2.,   0.,   0.,   0.,  0.),   # Wand out.
    (0.70, -.12,  1.55,  .66,   65.,  0.,  1.,   0.,   4.,   0.,   0.,   0.,  0.),
    (0.95, -.03,  1.78,  .73,   78.,  0.,  1.,   4.,   6.,   0.,   0.,   0.,  0.),   # At the mouth...
    (1.05, -.03,  1.78,  .71,   78.,  0.,  1.,   7.,   8.,   0.,   0.,   0.,  0.),   # ...blow.
    (1.50, -.03,  1.78,  .73,   78.,  0.,  1.,   3.,   6.,   0.,   0.,   0.,  0.),
    (1.78, -.12,  1.52,  .67,   62.,  0.,  1.,  -3., -18.,   9.,   4.,   0.,  0.),   # Looks up after them.
    (2.02, -.03,  1.78,  .73,   78.,  0.,  1.,   4.,   6.,   0.,   0.,   0.,  0.),
    (2.15, -.03,  1.78,  .71,   78.,  0.,  1.,   7.,   8.,   0.,   0.,   0.,  0.),   # Blow.
    (2.60, -.03,  1.78,  .73,   78.,  0.,  1.,   3.,   6.,   0.,   0.,   0.,  0.),
    (2.88, -.12,  1.52,  .67,   62.,  0.,  1.,  -3., -18.,  -9.,  -4.,   0.,  0.),
    (3.12, -.03,  1.78,  .73,   78.,  0.,  1.,   4.,   6.,   0.,   0.,   0.,  0.),
    (3.25, -.03,  1.78,  .70,   78.,  0.,  1.,   9.,  10.,   0.,   0.,   0.,  0.),   # A long blow.
    (3.85, -.03,  1.78,  .73,   78.,  0.,  1.,   3.,   6.,   0.,   0.,   0.,  0.),
    (4.20, -.16,  1.36,  .64,   55.,  0.,  1.,  -5., -22.,  10.,   6.,   0.,  0.),   # Watches them float.
    (4.70, -.16,  1.36,  .64,   55.,  0.,  1.,  -6., -24., -10.,  -6.,   0.,  0.),
    (5.20, -.16,  1.36,  .64,   55.,  0.,  1.,  -6., -24.,   8.,   5.,   0.,  0.),
    (5.60, -.16,  1.36,  .64,   55.,  0.,  1.,  -4., -16.,   2.,   0.,   0.,  0.),   # The last one sinks...
    (6.05, -.16,  1.36,  .64,   55.,  0.,  1.,  -1.,  -2.,   0.,  -3.,   0.,  0.),   # ...onto the nose.
    (6.20, -.16,  1.36,  .64,   55.,  0.,  1.,   0.,   0.,   0.,   0.,   0.,  0.),   # Pop!
    (6.30, -.18,  1.30,  .62,   50.,  0.,  1.,  -8., -14.,   0.,   6.,   0.,  1.),   # Flinch.
    (6.50, -.18,  1.32,  .62,   50.,  0.,  1.,  -3.,  -4.,   0.,   2.,   .8,  .3),
    (6.70, -.18,  1.32,  .62,   50.,  0.,  1.,  -1.,   6.,   0.,   0.,   1.,  0.),   # Rubs the nose.
    (7.05, -.18,  1.32,  .62,   50.,  0.,  1.,  -1.,   6.,   0.,   0.,   1.,  0.),
    (7.25, -.24,  1.20,  .64,   40.,  0.,  1.,   0.,   2.,   0.,   0.,   0.,  0.),
    (7.70, -.30,  1.10,  .64,   30.,  0.,  1.,   0.,   0.,   0.,   0.,   0.,  0.),   # Wand away.
    (8.00, -.30,  1.05,  .62,   20.,  0.,  0.,   0.,   0.,   0.,   0.,   0.,  0.),
)


def wand_mesh():
    """In rod space: the butt at the origin, the stick up +Y, the ring's plane across X."""
    mesh = Mesh()
    pink, ring_color = (.96, .55, .68, 1.), (.55, .82, .96, 1.)
    mesh.lathe(((TUBE, -.03), (TUBE, WAND)), pink, segments=4)
    # A triangular tube bent into a ring: the pet's whole budget leaves the props few faces.
    profile = [(RING + TUBE * 1.3 * math.cos(a), TUBE * 1.3 * math.sin(a))
               for a in (math.tau * i / 3 for i in range(4))]
    axis = Matrix.Translation((0., WAND + RING, 0.)) @ Matrix.Rotation(math.radians(-90.), 4, 'Z')
    mesh.lathe(profile, ring_color, segments=8, axis=axis)
    return mesh


def bubbles(idle, row):
    _, x, y, z, pitch, yaw, hold, lean, look, turn, tilt, rub, flinch = row
    pose, rig, keys = idle.pose, idle.rig, {}
    if flinch:
        pose.hips(keys, back=.02 * flinch, up=-.012 * flinch)
        pose.feet(keys)
    pose.bend(keys, lean=lean, look=look, turn=turn, tilt=tilt)
    orientation = rod_frame(pitch, yaw)
    butt = Vector((x, y, z)) - orientation @ Vector((0., WAND + RING, 0.))
    reach(rig, keys, 'R', Matrix.LocRotScale(butt, orientation, None) @ RIGHT_FIST, hold)
    if rub > 0:
        t = row[0]
        spot = pose.carried(keys, 'head', NOSE + Vector((.03 * math.sin(math.tau * 4.5 * t), 0., 0.)))
        pose.place_hand(keys, 'L', spot, rub, Vector((.9, -.7, .1)), .5, 'head')
    return keys


# ---------------------------------------------------------------------------------------
# Jump rope: a handle in each fist and eight rope pieces on their own joints.

HANDLE = Vector((0., .07, .06))  # The handle's middle in hand space, along hand X.
HANDLE_HALF, HANDLE_RADIUS, ROPE_RADIUS = .075, .026, .012
ROPE_FLOOR, ROPE_TOP, ROPE_REACH = .03, 2.42, .78
PRONE_TILT = 84.  # Degrees the flat-out body tips forward from standing.

# Seconds; the rope's turn (multiples of a full turn: whole numbers under the feet, .5 over
# the head); both feet up (units); the wrists' circle (0..1); the body (0 standing, 1 flat
# on the belly, 2 on hands and knees, 3 standing again); spine lean, head pitch and yaw
# (degrees); the pats (0..1); the rope pinned to the floor ahead (0..1); both hands
# together at the belly (0..1).
JUMP_ROPE = (
    # time turn   feet  wrist body  lean  look  turn  pat  pin  stow
    (0.00, .10,   0.,   0.,   0.,   0.,   0.,   0.,   0.,  0.,  0.),
    (0.30, .10,   0.,   0.,   0.,   0.,   2.,   0.,   0.,  0.,  0.),   # Rope out.
    (0.90, .10,   0.,   .4,   0.,   2.,   6.,   0.,   0.,  0.,  0.),   # Ready...
    (1.28, .78,   0.,   1.,   0.,   2.,   4.,   0.,   0.,  0.,  0.),
    (1.36, .93,   .085, 1.,   0.,   0.,   2.,   0.,   0.,  0.,  0.),   # Hop...
    (1.44, 1.06,  .085, 1.,   0.,   0.,   2.,   0.,   0.,  0.,  0.),
    (1.52, 1.18,  0.,   1.,   0.,   2.,   4.,   0.,   0.,  0.,  0.),
    (1.84, 1.78,  0.,   1.,   0.,   2.,   4.,   0.,   0.,  0.,  0.),
    (1.92, 1.93,  .085, 1.,   0.,   0.,   2.,   0.,   0.,  0.,  0.),   # ...hop.
    (2.00, 2.06,  .085, 1.,   0.,   0.,   2.,   0.,   0.,  0.,  0.),
    (2.10, 2.08,  0.,   .6,   0.,   2.,   4.,   0.,   0.,  0.,  0.),
    (2.24, 2.08,  0.,   .4,   0.,  -3.,  -6.,   0.,   0.,  0.,  0.),
    (2.44, 2.08,  0.,   .4,   0.,   2.,   12.,  0.,   0.,  0.,  0.),   # A proud nod...
    (2.64, 2.08,  0.,   .4,   0.,  -2.,  -4.,   0.,   0.,  0.,  0.),
    (2.84, 2.08,  0.,   .4,   0.,   2.,   12.,  0.,   0.,  0.,  0.),   # ...and another.
    (3.02, 2.08,  0.,   .6,   0.,   1.,   2.,   0.,   0.,  0.,  0.),
    (3.38, 2.78,  0.,   1.,   0.,   2.,   4.,   0.,   0.,  0.,  0.),
    (3.48, 2.93,  0.,   1.,   0.,   4.,   8.,   0.,   0.,  .4,  0.),   # Too late: it catches.
    (3.62, 2.94,  0.,   .6,   .35,  0.,   0.,   0.,   0.,  1.,  0.),   # Tipping over...
    (3.86, 2.94,  0.,   .2,   1.,   0.,  -8.,   0.,   0.,  1.,  0.),   # ...flat on its belly.
    (4.00, 2.94,  0.,   0.,   1.,   0.,  -4.,   0.,   0.,  1.,  0.),
    (4.55, 2.94,  0.,   0.,   1.,   0.,  -6.,   6.,   0.,  1.,  0.),
    (4.95, 2.94,  0.,   0.,   2.,   0.,   0.,   0.,   0.,  1.,  0.),   # Hands and knees...
    (5.45, 2.94,  0.,   0.,   3.,   0.,   0.,   0.,   0.,  1.,  0.),   # ...up.
    (5.65, 2.94,  0.,   0.,   3.,  -2.,  -6., -24.,   0.,  1.,  0.),   # Nothing happened.
    (5.80, 2.94,  0.,   0.,   3.,  -2.,  -8., -28.,   1.,  1.,  0.),   # Pat...
    (5.95, 2.94,  0.,   0.,   3.,  -2.,  -8., -28.,   0.,  1.,  0.),
    (6.10, 2.94,  0.,   0.,   3.,  -2.,  -8., -28.,   1.,  1.,  0.),   # ...pat.
    (6.30, 2.94,  0.,   0.,   3.,   0.,  -2., -10.,   0.,  .6,  .4),
    (6.80, 2.94,  0.,   0.,   3.,   2.,   8.,   0.,   0.,  0.,  1.),   # Rope away.
    (7.20, 2.94,  0.,   0.,   3.,   0.,   2.,   0.,   0.,  0.,  1.),
    (7.50, 2.94,  0.,   0.,   3.,   0.,   0.,   0.,   0.,  0.,  0.),
)


def handle_mesh():
    mesh = Mesh()
    red, cap = (.86, .26, .22, 1.), (.98, .86, .40, 1.)
    axis = Matrix.Translation(HANDLE) @ Matrix.Rotation(math.radians(-90.), 4, 'Z')
    mesh.lathe(((HANDLE_RADIUS, -HANDLE_HALF), (HANDLE_RADIUS, HANDLE_HALF)), red, segments=4,
               colors=(red,), axis=axis)
    del cap
    return mesh


def piece_mesh():
    """One rope piece in its joint's space: up +Y from the origin, one unit long."""
    mesh = Mesh()
    rope = (.98, .93, .80, 1.)
    mesh.lathe(((ROPE_RADIUS * 1.2, 0.), (ROPE_RADIUS * 1.2, 1.)), rope, segments=3)
    return mesh


class Prone:
    """Flat on the belly: idle's body tipped forward about the toes, the head lifted, the
    arms out ahead, the legs back, all lowered onto the floor."""

    def __init__(self, idle):
        self.idle = idle
        rig, keys = idle.rig, {}
        hips = rig.world({}, 'hips')
        toes = max(p.z for p, *_ in idle.pose.soles)
        pivot = Matrix.Translation(Vector((0., 0., toes)))
        tilt = Matrix.Rotation(math.radians(PRONE_TILT), 4, 'X')
        set_world(rig, keys, 'hips', pivot @ tilt @ pivot.inverted() @ hips)
        frame = rig.world(keys, 'spine').to_quaternion() @ rig.world({}, 'spine').to_quaternion().inverted()
        rig.turn(keys, 'head', frame @ angles(-48., 0., 0.) @ frame.inverted())
        for side, sign in (('L', 1.), ('R', -1.)):
            rig.turn(keys, f'thigh.{side}', frame @ angles(-14., 0., 0.) @ frame.inverted())
            goal = rig.world(keys, 'spine').translation + Vector((sign * .30, -.02, .50))
            INTER['FIDGETS']['REACTIONS']['arm'](rig, keys, side, goal, .95, Vector((sign * .8, .2, -.3)), .6)
        idle.floor.ground(keys, .002)
        self.keys = keys


def kneel(idle):
    """On hands and knees, halfway up: the hips low and back, the body bent forward, the
    feet planted and the hands on the floor ahead."""
    pose, rig, keys = idle.pose, idle.rig, {}
    pose.hips(keys, back=.10, up=-.30)
    pose.feet(keys)
    pose.bend(keys, lean=48., look=-30.)
    for side, sign in (('L', 1.), ('R', -1.)):
        goal = rig.world(keys, 'collar.' + side).translation + Vector((sign * .12, -.52, .40))
        INTER['FIDGETS']['REACTIONS']['arm'](rig, keys, side, goal, .95, Vector((sign * .8, .2, -.3)), .6)
    return keys


def rope_apex(turn, centre):
    """The rope's farthest point from the hands at `turn` (whole numbers under the feet):
    it rises behind the pet, passes over its head and comes down in front."""
    angle = math.tau * turn
    height = ROPE_FLOOR + (ROPE_TOP - ROPE_FLOOR) * (1. - math.cos(angle)) / 2.
    return Vector((centre.x, height, centre.z - ROPE_REACH * math.sin(angle)))


def rope_points(left, right, apex):
    """Points along a curve from `left` through `apex` to `right`."""
    middle = (left + right) / 2
    control = 2 * apex - middle
    return [(1 - u) ** 2 * left + 2 * u * (1 - u) * control + u ** 2 * right
            for u in (k / ROPE_PIECES for k in range(ROPE_PIECES + 1))]


def piece_matrix(start, end):
    along = end - start
    length = max(along.length, 1e-4)
    rotation = Vector((0., 1., 0.)).rotation_difference(along.normalized())
    return Matrix.LocRotScale(start, rotation, Vector((1., length, 1.)))


class JumpRope:
    def __init__(self, idle):
        self.idle = idle
        self.prone = Prone(idle).keys
        self.kneel = kneel(idle)

    def body(self, row):
        t, turn, feet, wrist, body, lean, look, twist, pats, _, stow = row
        idle = self.idle
        pose, rig, keys = idle.pose, idle.rig, {}
        if feet:
            pose.hips(keys, up=feet)
            pose.feet(keys, (0., feet, 0.), (0., feet, 0.))
        pose.bend(keys, lean=lean, look=look, turn=twist)
        # Hands out at the hips, circling with the rope; together at the belly to stow.
        angle = math.tau * turn
        for side, sign in (('L', 1.), ('R', -1.)):
            circle = Vector((0., .05 * math.sin(angle), -.05 * math.cos(angle))) * wrist
            out = Vector((sign * .44, .98, .22)) + circle
            goal = out.lerp(Vector((sign * .10, 1.05, .56)), smooth(stow))
            INTER['FIDGETS']['REACTIONS']['arm'](rig, keys, side, goal, 1., Vector((sign * .9, -.3, -.2)), .6)
        INTER['pat'](rig, keys, pats)
        if 0 < body < 3:
            if body <= 1:
                keys = blend_keys(keys, self.prone, smooth(body), rig)
            elif body <= 2:
                keys = blend_keys(self.prone, self.kneel, smooth(body - 1), rig)
            else:
                keys = blend_keys(self.kneel, keys, smooth(body - 2), rig)
            idle.floor.ground(keys, .002 * min(1., body, 3 - body))
        return keys

    def rope(self, keys, row):
        """World matrices of the rope pieces for a pose."""
        _, turn, *_, pin, _ = row
        rig = self.idle.rig
        root = rig.world(keys, 'root_motion').inverted()
        left = rig.world(keys, 'hand.L') @ HANDLE
        right = rig.world(keys, 'hand.R') @ HANDLE
        apex = rope_apex(turn, (left + right) / 2)
        pinned = Vector((0., ROPE_FLOOR, .42))
        apex = apex.lerp(pinned, smooth(pin))
        points = rope_points(left, right, apex)
        return [root @ piece_matrix(a, b) for a, b in zip(points, points[1:])]


# ---------------------------------------------------------------------------------------
# Sunbathe: sunglasses on a joint under the head.

GLASSES = Vector((0., 2.0, .445))   # Where the glasses sit, in idle's axes: before the eyes.
CARRY = Vector((.02, .12, .07))     # The glasses in the right fist, in hand space.
EYES = Vector((-.20, 1.98, .40))    # Right hand, bringing the glasses to the eyes.

# Seconds; the right hand at the eyes (0..1); the glasses on (0 in the hand, 1 worn); a
# nod (degrees); how far down the lie clip (0 standing, 1 on its back); the right foot up
# (0..1) and its wiggle (degrees); the stretch (0..1 of its arms-up pose).
SUNBATHE = (
    # time  hand  worn  nod   lie   foot  wiggle stretch
    (0.00,  0.,   0.,   0.,   0.,   0.,   0.,    0.),
    (0.30,  .3,   0.,   0.,   0.,   0.,   0.,    0.),    # Glasses out...
    (0.85,  1.,   0.,  -6.,   0.,   0.,   0.,    0.),    # ...up to the eyes...
    (1.10,  1.,   1.,  -6.,   0.,   0.,   0.,    0.),    # ...on.
    (1.35,  0.,   1.,   10.,  0.,   0.,   0.,    0.),    # A cool nod.
    (1.55,  0.,   1.,   0.,   0.,   0.,   0.,    0.),
    (2.85,  0.,   1.,   0.,   1.,   0.,   0.,    0.),    # Lies back.
    (3.40,  0.,   1.,   0.,   1.,   1.,   0.,    0.),    # One foot up...
    (3.80,  0.,   1.,   0.,   1.,   1.,   32.,   0.),    # ...wiggle...
    (4.20,  0.,   1.,   0.,   1.,   1.,  -32.,   0.),
    (4.60,  0.,   1.,   0.,   1.,   1.,   32.,   0.),    # ...wiggle.
    (5.00,  0.,   1.,   0.,   1.,   1.,  -32.,   0.),
    (5.40,  0.,   1.,   0.,   1.,   1.,   0.,    0.),
    (6.00,  0.,   1.,   0.,   1.,   0.,   0.,    0.),    # Soaking up the sun.
    (6.30,  0.,   1.,   0.,   1.,   0.,   0.,    0.),
    (7.55,  0.,   1.,   0.,   0.,   0.,   0.,    0.),    # Up again.
    (7.95,  1.,   1.,   0.,   0.,   0.,   0.,    0.),    # Hand to the glasses...
    (8.15,  1.,   0.,   0.,   0.,   0.,   0.,    0.),    # ...off...
    (8.70,  .2,   0.,   0.,   0.,   0.,   0.,    0.),    # ...and away.
    (8.85,  0.,   0.,   0.,   0.,   0.,   0.,    0.),
    (9.40,  0.,   0.,   0.,   0.,   0.,   0.,    1.),    # A stretch.
    (9.62,  0.,   0.,   0.,   0.,   0.,   0.,    1.),
    (9.98,  0.,   0.,   0.,   0.,   0.,   0.,    0.),
)
STRETCH_UP = 1.10  # The stretch clip's time with the arms overhead.


def glasses_mesh():
    """Sunglasses in their joint's space: centered on the bridge, lenses facing +Z."""
    mesh = Mesh()
    frame, lens = (.10, .09, .11, 1.), (.14, .16, .24, 1.)
    for side in (-1., 1.):
        center = Vector((side * .105, 0., .0))
        rim = [center + Vector((.088 * math.cos(a), .064 * math.sin(a), 0.))
               for a in (math.tau * (i + .5) / 6 for i in range(6))]
        inner = [center + (p - center) * .76 + Vector((0., 0., .004)) for p in rim]
        for i in range(6):
            j = (i + 1) % 6
            mesh.face((rim[i], rim[j], inner[j], inner[i]), frame)
        mesh.face(list(inner), lens)
        temple = [Vector((side * .19, .012, 0.)), Vector((side * .20, .012, -.22)),
                  Vector((side * .20, -.012, -.22)), Vector((side * .19, -.012, 0.))]
        mesh.face(temple if side > 0 else list(reversed(temple)), frame)
    bridge = [Vector((-.03, .025, .002)), Vector((.03, .025, .002)), Vector((.03, .008, .002)), Vector((-.03, .008, .002))]
    mesh.face(bridge, frame)
    return mesh


class Sunbathe:
    def __init__(self, idle, doc, blob):
        self.idle = idle
        self.stretch = LIE['Clip'](doc, blob, 'stretch')

    def body(self, row):
        t, hand, worn, nod, lie, foot, wiggle, stretch = row
        idle = self.idle
        pose, rig = idle.pose, idle.rig
        keys = {}
        if lie > 0:
            keys = {key: idle.lie.value(key, lie * INTER['LIE_DOWN']) for key in rig.tracks}
        elif stretch > 0:
            keys = {key: self.stretch.value(key, stretch * STRETCH_UP) for key in rig.tracks}
        if nod:
            rig.turn(keys, 'head', angles(nod, 0., 0.))
        if hand > 0:
            spot = pose.carried(keys, 'head', EYES)
            pose.place_hand(keys, 'R', spot, hand, Vector((-.9, -.6, -.1)), .5, 'head')
        if foot > 0:
            frame = rig.world(keys, 'spine').to_quaternion() @ rig.world({}, 'spine').to_quaternion().inverted()
            own = lambda q: frame @ q @ frame.inverted()
            rig.turn(keys, 'thigh.R', own(angles(-70. * foot, 0., 0.)))
            rig.turn(keys, 'shin.R', own(angles(20. * foot, 0., 0.)))
            rig.turn(keys, 'foot.R', own(angles(-10. * foot, wiggle, 0.)))
        if lie > 0:
            # Clear of the floor, so the thinned keys don't press the back into it between.
            idle.floor.ground(keys, .006 * min(1., lie / .3))
        return keys

    def glasses(self, keys, worn, rest):
        """The glasses joint's local matrix under the head: worn, or in the right fist."""
        rig = self.idle.rig
        head = rig.world(keys, 'head')
        carried = head.inverted() @ rig.world(keys, 'hand.R') @ Matrix.Translation(CARRY)
        a, b = carried.decompose(), rest.decompose()
        w = smooth(worn)
        return Matrix.LocRotScale(a[0].lerp(b[0], w), a[1].slerp(b[1], w), None)


# ---------------------------------------------------------------------------------------
# Butterfly: the scene's walk and gestures on idle.

BUTTERFLY_WALK, BUTTERFLY_STOP = 1.7, 3.5   # src/scene.rs BUTTERFLY_WALK, BUTTERFLY_STOP

# Seconds; walking (0..1); head pitch, yaw and roll, spine lean (degrees); both hands up
# and ahead to swipe (0..1); the right hand up waving (0..1); a tremble while it holds
# still (0..1).
BUTTERFLY = (
    # time  walk  look  turn  tilt  lean  swipe wave  still
    (0.00,  0.,   0.,   0.,   0.,   0.,   0.,   0.,   0.),
    (0.45,  0.,  -14.,  30.,  6.,  -2.,   0.,   0.,   0.),   # There it is...
    (0.80,  0.,  -16., -34., -6.,  -2.,   0.,   0.,   0.),   # ...round the head...
    (1.10,  0.,  -10.,  30.,  6.,  -2.,   0.,   0.,   0.),
    (1.40,  0.,  -16., -34., -6.,  -2.,   0.,   0.,   0.),   # ...and round again.
    (1.70,  0.,  -10.,  20.,  0.,   0.,   0.,   0.,   0.),
    (2.00,  1.,  -8.,   16.,  0.,   2.,   0.,   0.,   0.),   # After it.
    (3.20,  1.,  -8.,   16.,  0.,   2.,   0.,   0.,   0.),
    (3.50,  0.,  -10.,  12.,  0.,   3.,   0.,   0.,   0.),
    (3.66,  0.,  -14.,  10.,  0.,   6.,   .3,   0.,   0.),
    (3.82,  0.,  -20.,  8.,   0.,   10.,  1.,   0.,   0.),   # Swipe! Missed.
    (4.02,  0.,  -24.,  6.,   0.,   2.,   .2,   0.,   0.),
    (4.24,  0.,  -16.,  10.,  0.,   6.,   .3,   0.,   0.),
    (4.38,  0.,  -22.,  8.,   0.,   10.,  1.,   0.,   0.),   # Swipe! Missed again.
    (4.60,  0.,  -28.,  0.,   0.,   -2.,  .2,   0.,   0.),
    (5.00,  0.,  -30.,  0.,   0.,   -4.,  0.,   0.,   0.),   # It comes down...
    (5.30,  0.,  -32.,  0.,   0.,   -5.,  0.,   0.,   .3),   # ...onto the head. Still!
    (6.20,  0.,  -32.,  0.,   0.,   -5.,  0.,   0.,   1.),
    (7.10,  0.,  -32.,  0.,   0.,   -5.,  0.,   0.,   1.),
    (7.45,  0.,  -26.,  22.,  0.,   -3.,  0.,   .6,   0.),   # Off it goes...
    (7.75,  0.,  -24.,  26.,  0.,   -2.,  0.,   1.,   0.),   # ...bye!
    (8.40,  0.,  -20.,  22.,  0.,   -2.,  0.,   1.,   0.),
    (8.70,  0.,  -6.,   6.,   0.,   0.,   0.,   .2,   0.),
    (9.00,  0.,   0.,   0.,   0.,   0.,   0.,   0.,   0.),
)


class Butterfly:
    def __init__(self, idle, doc, blob):
        self.idle = idle
        self.scenes = SCENES['Scenes'](doc, blob)

    def body(self, row):
        t, walk, look, turn, tilt, lean, swipe, wave, still = row
        idle = self.idle
        pose, rig, keys = idle.pose, idle.rig, {}
        if walk > 0:
            self.scenes.walk(keys, (t - BUTTERFLY_WALK) * 1.0 + .16, walk)
        tremble = .8 * still * math.sin(math.tau * 9. * t)
        rig.turn(keys, 'spine', angles(lean, 0., tremble))
        rig.turn(keys, 'head', angles(look, turn, tilt))
        for side, sign in (('L', 1.), ('R', -1.)):
            if swipe > 0:
                goal = rig.world(keys, 'spine').translation + Vector((sign * .16, 1.02, .52))
                INTER['FIDGETS']['REACTIONS']['arm'](rig, keys, side, goal, swipe, Vector((sign * .8, -.4, -.3)), .7)
        if wave > 0:
            goal = rig.world(keys, 'spine').translation + Vector((-.52, 1.00, .32))
            INTER['FIDGETS']['REACTIONS']['arm'](rig, keys, 'R', goal, wave, Vector((-.8, -.3, -.4)), .7)
            spine = rig.world(keys, 'spine').to_quaternion() @ rig.world({}, 'spine').to_quaternion().inverted()
            rig.turn(keys, 'hand.R', Quaternion(spine @ Vector((0., 0., 1.)), math.radians(28. * wave * math.sin(math.tau * 2.6 * t))))
        return keys


# ---------------------------------------------------------------------------------------
# Hang: from climb-top's first key, the climbing pose at the top of the side.

# Seconds; the lower hand up beside the other on the edge (0..1); how far the body sinks
# below the hands (units); the swing about the hands (degrees; positive swings the feet
# out from the wall); the legs kicking (degrees about the hips, positive forward toward
# the wall); the knees bent (degrees).
HANG = (
    # time  both  sink  swing kick  knees
    (0.00,  0.,   0.,   0.,   0.,   0.),
    (0.30,  1.,   .04,  2.,   -4.,  8.),    # Both hands on the edge...
    (0.55,  1.,   .08,  4.,   -6.,  10.),   # ...feet off the wall, hanging.
    (0.85,  1.,   .09,  14.,  -30., 4.),    # Swing out...
    (1.20,  1.,   .09, -8.,   22.,  14.),   # ...and back.
    (1.55,  1.,   .09,  13.,  -28., 4.),    # Out again...
    (1.90,  1.,   .09, -6.,   18.,  12.),   # ...and back.
    (2.20,  1.,   .06,  2.,   -4.,  8.),
    (2.60,  0.,   0.,   0.,   0.,   0.),    # Feet back on the wall.
)


class Hanging:
    """climb-top's first key with the root at rest: the pose the app climbs from."""

    def __init__(self, doc, blob):
        self.rig = rig = Rig(doc, blob, 'climb-top')
        root = rig.index('root_motion')
        for path in ('translation', 'rotation', 'scale'):
            if (root, path) in rig.base:
                rig.base[root, path] = tuple(rig.nodes[root].get(path, RIG['DEFAULTS'][path]))
        self.hands = {side: rig.world({}, f'hand.{side}') for side in 'LR'}
        # The higher hand holds the edge; the other may join it there, mirrored.
        high, low = sorted('LR', key=lambda side: -self.hands[side].translation.y)
        location, rotation, _ = self.hands[high].decompose()
        mirrored = Quaternion((rotation.w, rotation.x, -rotation.y, -rotation.z))
        self.edge = {high: self.hands[high],
                     low: Matrix.LocRotScale(Vector((-location.x, location.y, location.z)), mirrored, None)}
        self.low = low
        self.grip = Vector((0., location.y, location.z))

    def pose(self, row):
        _, both, sink, swing, kick, knees = row
        rig, keys = self.rig, {}
        hips = rig.world(keys, 'hips')
        pivot = Matrix.Translation(self.grip)
        turned = Matrix.Translation((0., -sink, 0.)) @ pivot @ Matrix.Rotation(math.radians(swing), 4, 'X') \
            @ pivot.inverted() @ hips
        set_world(rig, keys, 'hips', turned)
        for side in 'LR':
            rig.turn(keys, f'thigh.{side}', Quaternion((1., 0., 0.), math.radians(-kick)))
            rig.turn(keys, f'shin.{side}', Quaternion((1., 0., 0.), math.radians(knees)))
            goal = self.hands[side]
            if side == self.low and both > 0:
                a, b = goal.decompose(), self.edge[side].decompose()
                w = smooth(both)
                goal = Matrix.LocRotScale(a[0].lerp(b[0], w), a[1].slerp(b[1], w), None)
            reach(rig, keys, side, goal, 1.)
        return keys


# ---------------------------------------------------------------------------------------

NAMES = ('bubbles', 'butterfly', 'jump-rope', 'sunbathe', 'hang')
JOINTS = tuple(f'jump-rope.{i}' for i in range(ROPE_PIECES)) + ('sunbathe.glasses',)


def strip(doc):
    """The source without its M22 clips and prop primitives; the joints stay."""
    doc['animations'] = [clip for clip in doc['animations'] if clip['name'] not in NAMES]
    names = [m.get('name', '') for m in doc['materials']]
    ours = [i for i, name in enumerate(names) if name in MATERIALS.values()]
    require(ours == list(range(len(names) - len(ours), len(names))), 'M22 materials must come last')
    keep = len(names) - len(ours)
    for mesh in doc['meshes']:
        mesh['primitives'] = [p for p in mesh['primitives'] if p.get('material', 0) < keep]
    doc['materials'] = doc['materials'][:keep]


def ensure_joint(writer, name, parent, local):
    """The joint's node, skin index and bind matrix, added if the source lacks it."""
    nodes = writer.doc['nodes']
    existing = next((i for i, n in enumerate(nodes) if n.get('name') == name), None)
    if existing is None:
        return writer.add_joint(name, parent, local)
    node = nodes[existing]
    require((Vector(node['translation']) - local.translation).length < 1e-5, f'{name} rest moved')
    # The bind as Writer.add_joint made it, so a rerun maps the prop's mesh the same way.
    skin = writer.skin
    binds = float_rows(writer.doc, bytes(writer.blob), skin['inverseBindMatrices'], 'MAT4', 16)
    parent_ibm = Matrix([binds[skin['joints'].index(writer.index(parent))][i:i + 4]
                         for i in range(0, 16, 4)]).transposed()
    return existing, writer.joint(name), parent_ibm.inverted() @ local


def write_clip(writer, name, rig, tracks, extra):
    """tools/add-naiwa-interactions.py's writer, plus tracks on the new joints."""
    INTER['write_clip'](writer, name, rig, tracks)
    clip = writer.doc['animations'][-1]
    inputs = {}
    for (node, path), (times, rows) in extra.items():
        if tuple(times) not in inputs:
            inputs[tuple(times)] = writer.accessor([(t,) for t in times], 'SCALAR', bounds=True)
        kind = 'VEC4' if path == 'rotation' else 'VEC3'
        clip['channels'].append({'sampler': len(clip['samplers']), 'target': {'node': node, 'path': path}})
        clip['samplers'].append({'input': inputs[tuple(times)], 'output': writer.accessor(rows, kind),
                                 'interpolation': 'LINEAR'})


def trs_rows(matrices):
    out = {'translation': [], 'rotation': [], 'scale': []}
    previous = None
    for m in matrices:
        location, rotation, scale = m.decompose()
        q = quat_xyzw(rotation.normalized())
        if previous and sum(a * b for a, b in zip(q, previous)) < 0:
            q = tuple(-v for v in q)
        previous = q
        out['translation'].append(tuple(location))
        out['rotation'].append(q)
        out['scale'].append(tuple(scale))
    return out


def thin_extra(beats, rows_by_key, turn=1., move=.003):
    """Thin the new joints' tracks: rotations to `turn` degrees, positions and scales to
    `move` units."""
    times = [beat[0] for beat in beats]
    out = {}
    for key, rows in rows_by_key.items():
        if all(max(abs(a - b) for a, b in zip(row, rows[0])) < 1e-6 for row in rows):
            out[key] = [times[0]], [rows[0]]
            continue
        limit = turn if key[1] == 'rotation' else move
        kept = INTER['thin'](times, rows, key[1], lambda j: limit)
        out[key] = [times[i] for i in kept], [rows[i] for i in kept]
    return out


def check_kept(before, after):
    """Everything outside M22 decodes as before; nodes and joints may only be appended."""
    (old, old_blob), (new, new_blob) = before, after
    elements = SHOWS['elements']
    for a, b in zip(old['nodes'], new['nodes']):
        children = a.get('children', [])
        require({k: v for k, v in a.items() if k != 'children'} == {k: v for k, v in b.items() if k != 'children'}
                and b.get('children', [])[:len(children)] == children, f'node {a.get("name")} changed')
    for a, b in zip(old['skins'], new['skins'], strict=True):
        require(b['joints'][:len(a['joints'])] == a['joints'], 'skin joints changed')
        old_ibm = elements(old, old_blob, a['inverseBindMatrices'])[2]
        require(elements(new, new_blob, b['inverseBindMatrices'])[2][:len(old_ibm)] == old_ibm, 'binds changed')
    keep = [m for m in old['materials'] if m.get('name') not in MATERIALS.values()]
    require(new['materials'][:len(keep)] == keep, 'materials changed')
    for mesh_a, mesh_b in zip(old['meshes'], new['meshes'], strict=True):
        old_prims = [p for p in mesh_a['primitives'] if p.get('material', 0) < len(keep)]
        for a, b in zip(old_prims, mesh_b['primitives']):
            for key in a['attributes']:
                require(elements(old, old_blob, a['attributes'][key]) == elements(new, new_blob, b['attributes'][key]),
                        f'mesh {key} changed')
            require(elements(old, old_blob, a['indices']) == elements(new, new_blob, b['indices']), 'indices changed')
    old_clips = [c for c in old['animations'] if c['name'] not in NAMES]
    new_clips = [c for c in new['animations'] if c['name'] not in NAMES]
    require([c['name'] for c in old_clips] == [c['name'] for c in new_clips], 'clip order changed')
    for a, b in zip(old_clips, new_clips):
        require([c['target'] for c in a['channels']] == [c['target'] for c in b['channels']], f'{a["name"]} changed')
        for sa, sb in zip(a['samplers'], b['samplers'], strict=True):
            require(elements(old, old_blob, sa['input']) == elements(new, new_blob, sb['input'])
                    and elements(old, old_blob, sa['output']) == elements(new, new_blob, sb['output']),
                    f'{a["name"]} keys changed')


def primitive(writer, name, parts):
    positions, normals, colors, joints, indices = [], [], [], [], []
    for mesh, matrix, joint in parts:
        p, n = mesh.mapped(matrix)
        base = len(positions)
        positions += p
        normals += n
        colors += mesh.colors
        joints += [joint] * len(p)
        indices += [base + k for k in mesh.indices]
    writer.primitive(MATERIALS[name], positions, normals, colors, joints, indices, roughness=.55)
    return len(indices) // 3


def rework(data):
    doc, blob = GLB['load_glb'](data)
    before = GLB['load_glb'](data)
    names = [clip['name'] for clip in doc['animations']]
    order = names + [name for name in NAMES if name not in names]
    strip(doc)
    writer = SHOWS['SharedWriter'](doc, blob)
    root = 'root_motion'
    rope_joints = [ensure_joint(writer, f'jump-rope.{i}', root, Matrix.Translation((0., .02, .3 + .05 * i)))
                   for i in range(ROPE_PIECES)]
    blob = bytes(writer.blob)
    idle = INTER['Idle'](doc, blob)
    head = idle.rig.world({}, 'head')
    worn = head.inverted() @ Matrix.Translation(GLASSES)
    glasses_joint = ensure_joint(writer, 'sunbathe.glasses', 'head', worn)
    blob = bytes(writer.blob)
    idle = INTER['Idle'](doc, blob)
    rig = idle.rig
    report = []

    def finish(name, beats, poses, extra_rows=None, base_rig=None, standing=None, check_soles=True,
               on_floor=True, loose=None, extra_tolerance=(1., .003)):
        base_rig = base_rig or rig
        frames = FIDGETS['REACTIONS']['tracks'](base_rig, poses)
        moving = {key: rows for key, rows in frames.items()
                  if any(max(abs(a - b) for a, b in zip(row, base_rig.base[key])) > 1e-6 for row in rows)}
        if loose is None:
            loose = [not s for s in (standing or [True] * len(beats))]
        tracks = INTER['thin_tracks'](base_rig, beats, moving, loose)
        played = INTER['played'](beats, tracks)
        slip = 0.
        if check_soles:
            planted = [keys for keys, s in zip(played, standing or [True] * len(beats)) if s]
            slip, _ = FIDGETS['sole_check'](idle.pose, doc, bytes(writer.blob), planted)
        lowest = 0.
        if on_floor:
            # Only where the clip itself holds the pet up: the walk it borrows is its own.
            floor = INTER['Floor'](doc, bytes(writer.blob), base_rig)
            depths = [(floor.lowest(keys), beat[0]) for keys, s, beat in zip(played, standing or [True] * len(beats), beats)
                      if s or name != 'butterfly']
            low, at = min(depths)
            lowest = (low - floor.level) * POINTS
            if lowest <= -.5:
                print(f'{name}: lowest {lowest:.3f} pt at {at:.2f} s; unthinned',
                      (min(floor.lowest(k) for k in poses) - floor.level) * POINTS)
        require(slip < .5 and lowest > -.5, f'{name}: soles slip {slip:.3f} pt, lowest {lowest:.3f} pt')
        extra = thin_extra(beats, extra_rows or {}, *extra_tolerance)
        all_tracks = dict(base_rig.tracks)
        base_rig.tracks = {key: target for key, target in all_tracks.items()
                           if key in tracks or not FIDGETS['at_rest'](doc, base_rig, key)}
        write_clip(writer, name, base_rig, tracks, extra)
        base_rig.tracks = all_tracks
        keys = sum(len(t) for t, _ in tracks.values()) + sum(len(t) for t, _ in extra.values())
        report.append((name, beats[-1][0], keys, len(tracks) + len(extra), slip, lowest))

    def sample(table):
        return list(hermite(table, FIDGETS['RATE']))

    def ends(poses):
        poses[0], poses[-1] = {}, {}
        return poses

    # Bubbles.
    beats = sample(BUBBLES)
    finish('bubbles', beats, ends([bubbles(idle, b) for b in beats]))

    # Butterfly: the soles carry the walk only while the app moves the pet along.
    butterfly = Butterfly(idle, doc, bytes(writer.blob))
    beats = sample(BUTTERFLY)
    finish('butterfly', beats, ends([butterfly.body(b) for b in beats]),
           standing=[b[1] == 0 for b in beats])

    # Jump rope, with the rope pieces' joints.
    jump = JumpRope(idle)
    beats = sample(JUMP_ROPE)
    poses = ends([jump.body(b) for b in beats])
    pieces = [[] for _ in range(ROPE_PIECES)]
    for keys, beat in zip(poses, beats):
        for i, matrix in enumerate(jump.rope(keys, beat)):
            pieces[i].append(matrix)
    extra = {}
    for (node, _, _), matrices in zip(rope_joints, pieces):
        for path, rows in trs_rows(matrices).items():
            extra[node, path] = rows
    finish('jump-rope', beats, poses, extra,
           standing=[b[4] in (0., 3.) and b[2] == 0 for b in beats],
           loose=[.2 < b[4] < 1.8 for b in beats], extra_tolerance=(2.5, .008))

    # Sunbathe, with the glasses' joint.
    sun = Sunbathe(idle, doc, bytes(writer.blob))
    beats = sample(SUNBATHE)
    poses = ends([sun.body(b) for b in beats])
    rest = worn
    rows = trs_rows([sun.glasses(keys, b[2], rest) for keys, b in zip(poses, beats)])
    extra = {(glasses_joint[0], path): values for path, values in rows.items()}
    finish('sunbathe', beats, poses, extra, standing=[b[4] == 0 and b[7] == 0 for b in beats],
           loose=[b[4] > .6 for b in beats])

    # Hang, from the climbing pose; nothing is planted on the floor.
    hanging = Hanging(doc, bytes(writer.blob))
    beats = sample(HANG)
    finish('hang', beats, ends([hanging.pose(b) for b in beats]), base_rig=hanging.rig, check_soles=False,
           on_floor=False)

    # Props.
    triangles = {}
    hand_r, hand_l = writer.bind('hand.R'), writer.bind('hand.L')
    triangles['bubbles'] = primitive(writer, 'bubbles', [(wand_mesh(), hand_r @ RIGHT_FIST.inverted(), writer.joint('hand.R'))])
    parts = [(handle_mesh(), hand_l, writer.joint('hand.L')), (handle_mesh(), hand_r, writer.joint('hand.R'))]
    parts += [(piece_mesh(), bind, joint) for _, joint, bind in rope_joints]
    triangles['jump-rope'] = primitive(writer, 'jump-rope', parts)
    triangles['sunbathe'] = primitive(writer, 'sunbathe', [(glasses_mesh(), glasses_joint[2], glasses_joint[1])])

    clips = {clip['name']: clip for clip in doc['animations']}
    doc['animations'] = [clips[name] for name in order]
    packed = SHOWS['compact'](doc, writer.blob)
    check_kept(before, (doc, packed))
    output = GLB['dump_glb'](doc, packed)
    require(len(output) <= 2_000_000, f'GLB exceeds 2 MB ({len(output)} bytes)')
    counted, sizes = set(), {}
    for clip in doc['animations']:
        sizes[clip['name']] = SHOWS['clip_bytes'](doc, clip, counted)
    for name, seconds, keys, tracks, slip, lowest in report:
        clip = clips[name]
        added = sizes[name] + sum(len(str(part)) for part in (clip['channels'], clip['samplers']))
        print(f'{name:10s} {seconds:4.2f} s {keys:4d} keys in {tracks:2d} moving tracks '
              f'~{added:6d} bytes; soles slip {slip:.3f} pt, lowest {lowest:+.3f} pt')
        require(added <= BUDGET, f'{name} adds about {added} bytes')
    print('prop triangles', triangles, 'joints', len(doc['skins'][0]['joints']))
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
