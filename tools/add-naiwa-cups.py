#!/usr/bin/env python3
"""Append Naiwa's M16 cup-stacking clip and its two chunky cups to a trusted GLB.

Run with Blender (or a Python interpreter with bpy):
    blender -b --factory-startup --python-exit-code 1 --python tools/add-naiwa-cups.py -- source.glb output.glb
Seated, Naiwa stacks a mustard cup on a teal one; the top cup tips back, the belly traps
it, Naiwa looks away as if nothing happened, then tidies both away. The clip starts and
ends at sit's last key so the app resumes the seated rest. Draw prop:cups only during
cups, in [0.28, 3.10) seconds. The bottom cup rides hand.L; the top cup has its own joint
under hand.R so it can leave the hand while it tips.
"""

import argparse
import math
from pathlib import Path
import runpy
import sys

import bpy  # noqa: F401  Initializes mathutils in Blender's Python wheel.
from mathutils import Matrix, Quaternion, Vector


RIG = runpy.run_path(str(Path(__file__).with_name('naiwa-rig.py')))
require, angles, hermite, quat_xyzw = RIG['require'], RIG['angles'], RIG['hermite'], RIG['quat_xyzw']
reach, Rig, Writer, Mesh = RIG['reach'], RIG['Rig'], RIG['Writer'], RIG['Mesh']

CLIP = 'cups'
MATERIAL = 'prop:cups'
VISIBLE = (.28, 3.10)
HALF = .125        # Half a cup's height: chunky enough to read on the small pet.
RIM = .185
BODY = .168

# Seconds; bottom cup and carried top cup centers relative to the stacking spot (XYZ
# each); top cup carried (1) or left on the stack (0); its tip toward the belly (degrees);
# right hand on the top cup (1) or steadying the bottom one (0); chest lean; head pitch,
# yaw and roll (degrees; positive pitch looks down); arm strength (both hands). The tip is
# a fraction of C.
# With both hands on the bottom cup, only the belly is left to catch the top one.
# C is the tip at which the cup's rim meets the sitting belly, measured from the mesh.
C = 1.
BEATS = (
    (0.00, .40, -.10, -.25,  -.40, -.10, -.25,  1., 0.,  1., 0., 0.,  0.,  0., 0.),
    (0.15, .40, -.10, -.25,  -.40, -.10, -.25,  1., 0.,  1., 0., 3., -3.,  0., .55),
    (0.28, .38, -.08, -.22,  -.38, -.08, -.22,  1., 0.,  1., 0., 6., -4.,  0., 1.),   # Cups show.
    (0.55, .12, -.02, -.05,  -.16, .06,  -.02,  1., 0.,  1., 1., 10., 0.,  0., 1.),
    (0.80, 0.,  0.,   0.,    -.05, .23,  0.,    1., 0.,  1., 2., 12., 0.,  0., 1.),
    (1.02, 0.,  0.,   0.,    0.,   .175, 0.,    1., 0.,  1., 2., 12., 0.,  0., 1.),   # Stacked.
    (1.14, 0.,  0.,   0.,    0.,   .17,  0.,    0., 0.,  1., 2., 11., 0.,  0., 1.),
    (1.30, 0.,  0.,   0.,    0.,   .17,  0.,    0., C*.08, 0., 2., 10., 3.,  0., 1.),   # Steadies the base.
    (1.42, 0.,  0.,   0.,    0.,   .17,  0.,    0., C*.5, 0., 5., 4.,  0.,  0., 1.),   # Tips.
    (1.54, 0.,  0.,   0.,    0.,   .17,  0.,    0., C,  0., 9., 8.,  0.,  0., 1.),   # Belly catch.
    (1.64, 0.,  0.,   0.,    0.,   .17,  0.,    0., C*.97, 0., 8., 9.,  0.,  0., 1.),
    (1.84, 0.,  0.,   0.,    0.,   .17,  0.,    0., C*.97, 0., 8., -6., 24., 7., 1.),  # Nothing to see.
    (2.18, 0.,  0.,   0.,    0.,   .17,  0.,    0., C*.97, 0., 8., -7., 26., 8., 1.),
    (2.34, 0.,  0.,   0.,    0.,   .17,  0.,    0., C*.97, 0., 8., 6.,  6.,  2., 1.),
    (2.48, 0.,  0.,   0.,    0.,   .17,  0.,    0., C*.88, 1., 7., 9.,  0.,  0., 1.),   # Takes hold.
    (2.62, 0.,  0.,   0.,    0.,   .17,  0.,    0., 0.,  1., 4., 8.,  0.,  0., 1.),   # Rights it.
    (2.70, 0.,  0.,   0.,    0.,   .17,  0.,    1., 0.,  1., 4., 7., -1.,  0., 1.),
    (2.88, .12, -.03, -.06,  -.16, .05,  -.05,  1., 0.,  1., 2., 5., -2.,  0., 1.),
    (3.10, .38, -.08, -.22,  -.38, -.08, -.22,  1., 0.,  1., 0., 4., -4.,  0., 1.),   # Stowed.
    (3.28, .40, -.10, -.25,  -.40, -.10, -.25,  1., 0.,  1., 0., 2., -2.,  0., .45),
    (3.46, .40, -.10, -.25,  -.40, -.10, -.25,  1., 0.,  1., 0., 0.,  0.,  0., 0.),
)


def cup_mesh(color, shade):
    """A chunky tumbler centered at the origin, open at +Y, with a white lip."""
    mesh = Mesh()
    lip, inside = (.97, .96, .92, 1.), tuple(c*.55 for c in shade[:3]) + (1.,)
    outer = mesh.lathe(((BODY - .006, -HALF), (BODY + .004, -HALF + .012), (BODY, HALF - .03),
                        (RIM, HALF)), color, segments=8, colors=(shade, color, lip))
    mesh.cap(outer[0], shade, up=False)
    k = (BODY - .026) / RIM
    inner = [[Vector((p.x*k, HALF, p.z*k)) for p in outer[-1]]]
    # The lip's top face, then a short inner wall and floor so the mouth reads as open.
    for i in range(len(outer[-1])):
        j = (i + 1) % len(outer[-1])
        mesh.face((outer[-1][i], inner[0][i], inner[0][j], outer[-1][j]), lip)
    floor = [Vector((p.x, -HALF + .03, p.z)) for p in inner[0]]
    for i in range(len(floor)):
        j = (i + 1) % len(floor)
        mesh.face((inner[0][i], floor[i], floor[j], inner[0][j]), inside)
    mesh.cap(floor, inside, up=True)
    return mesh


def grip(sign):
    """Cola's fist around a can, scaled to the narrower cup (sign +1 left, -1 right)."""
    can = RIG['COLA']['grip_in_can'](sign)
    location, rotation, _ = can.decompose()
    return Matrix.LocRotScale(location * (BODY + .03) / .195, rotation, None)


def belly_front(doc, blob, rig, keys, height):
    """The sitting belly's front-most point near the middle, at `height`."""
    positions, joints, weights, binds = RIG['body_mesh'](doc, blob)
    points = RIG['skin_points'](doc, blob, rig, keys, joints, positions, weights, binds)
    near = [p for p in points if abs(p.x) < .12 and abs(p.y - height) < .05]
    require(near, 'no belly points at that height')
    return max(p.z for p in near)


def blend(a, b, weight):
    return Matrix.LocRotScale(a.translation.lerp(b.translation, weight),
                              a.to_quaternion().slerp(b.to_quaternion(), weight), None)


def catch_angle(doc, blob, rig, spot):
    """The largest tip, in degrees, before the top cup's rim reaches the belly, less a
    degree so it rests on the surface rather than in it."""
    positions, joints, weights, binds = RIG['body_mesh'](doc, blob)
    body = RIG['skin_points'](doc, blob, rig, {}, joints, positions, weights, binds)
    stack = Matrix.Translation(spot + Vector((0., 2*HALF, 0.)))
    pivot = Matrix.Translation((0., -HALF, -BODY))
    rim = [Vector((RIM*math.cos(a), y, RIM*math.sin(a)))
           for a in (math.tau*i/16 for i in range(16)) for y in (HALF, 0., -HALF)]
    for degrees in range(1, 90):
        cup = stack @ pivot @ Matrix.Rotation(-math.radians(degrees), 4, 'X') @ pivot.inverted()
        for point in (cup @ p for p in rim):
            near = [b.z for b in body if abs(b.x - point.x) < .05 and abs(b.y - point.y) < .05]
            if near and point.z <= max(near) + .004:
                return degrees - 1.
    raise ValueError('the tipping cup never reaches the belly')


def poses(doc, blob, rig, beats):
    """The stacking spot sits in front of the belly, where both short arms reach; the top
    cup tips back onto the belly, below the chin."""
    height = .80
    spot = Vector((0., height, belly_front(doc, blob, rig, {}, height) + RIM + .03))
    catch = catch_angle(doc, blob, rig, spot)
    print(f'cups: stacking spot {tuple(round(v, 3) for v in spot)}, rim meets the belly at {catch:.0f} degrees')
    left, right = grip(1.), grip(-1.)
    base_spine = rig.world({}, 'spine')
    rows = []
    for t, bx, by, bz, tx, ty, tz, held, tip, grab, lean, look, turn, tilt, strength in beats:
        tip *= catch
        keys = {}
        rig.turn(keys, 'spine', angles(lean, 0., 0.))
        rig.turn(keys, 'head', angles(look, turn, tilt))
        # Leaning in carries the cups with the chest.
        chest = rig.world(keys, 'spine') @ base_spine.inverted()
        bottom = chest @ Matrix.Translation(spot + Vector((bx, by, bz)))
        carried = chest @ Matrix.Translation(spot + Vector((tx, ty, tz)))
        # A tipping cup pivots on its back rim edge, falling toward the belly.
        stack = bottom @ Matrix.Translation((0., 2*HALF, 0.))
        pivot = Matrix.Translation((0., -HALF, -BODY))
        placed = stack @ pivot @ Matrix.Rotation(-math.radians(tip), 4, 'X') @ pivot.inverted()
        top = blend(placed, carried, held)
        reach(rig, keys, 'L', bottom @ left, strength)
        reach(rig, keys, 'R', blend(bottom @ right, top @ right, grab), strength)
        rows.append((keys, bottom, top))
    return rows


def append_cups(source):
    doc, original = RIG['GLB']['load_glb'](source)
    names = {a['name'] for a in doc['animations']}
    require({'sit', 'fan'} <= names and CLIP not in names, 'expected sit and fan, but no cups')
    rig = Rig(doc, original, 'sit', last=True)
    beats = list(hermite(BEATS, 60))
    rows = poses(doc, original, rig, beats)
    writer = Writer(doc, original)
    left, right = grip(1.), grip(-1.)
    rest_top = right.inverted()
    top_node, top_joint, top_bind = writer.add_joint('cups.top', 'hand.R', rest_top)

    moved = {key for keys, _, _ in rows for key in keys}
    tracks = {key: [] for key in moved}
    top_rows = []
    for keys, bottom, top in rows:
        for key in moved:
            tracks[key].append(keys.get(key, rig.base[key]))
        top_rows.append(rig.world(keys, 'hand.R').inverted() @ top)
    for (_, path), values in tracks.items():
        if path == 'rotation':
            for i in range(1, len(values)):
                if sum(a*b for a, b in zip(values[i], values[i-1])) < 0:
                    values[i] = tuple(-v for v in values[i])
    translations, rotations, previous = [], [], None
    for m in top_rows:
        location, rotation, _ = m.decompose()
        q = quat_xyzw(rotation)
        if previous and sum(a*b for a, b in zip(q, previous)) < 0:
            q = tuple(-v for v in q)
        previous = q
        translations.append(tuple(location))
        rotations.append(q)
    writer.clip(CLIP, rig, beats, tracks,
                [(top_node, 'translation', translations), (top_node, 'rotation', rotations)])

    teal = cup_mesh((.10, .66, .64, 1.), (.05, .46, .46, 1.))
    mustard = cup_mesh((1., .74, .12, 1.), (.86, .55, .04, 1.))
    p1, n1 = teal.mapped(writer.bind('hand.L') @ left.inverted())
    p2, n2 = mustard.mapped(top_bind)
    joints = [writer.joint('hand.L')] * len(p1) + [top_joint] * len(p2)
    indices = teal.indices + [len(p1) + i for i in mustard.indices]
    writer.primitive(MATERIAL, p1 + p2, n1 + n2, teal.colors + mustard.colors, joints, indices,
                     roughness=.55)
    return writer.finish()


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('source', type=Path)
    parser.add_argument('output', type=Path)
    argv = sys.argv[sys.argv.index('--') + 1:] if '--' in sys.argv else sys.argv[1:]
    args = parser.parse_args(argv)
    if args.source.resolve() == args.output.resolve():
        parser.error('source and output must be different files')
    args.output.write_bytes(append_cups(args.source.read_bytes()))


if __name__ == '__main__':
    main()
