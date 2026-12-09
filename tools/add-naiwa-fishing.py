#!/usr/bin/env python3
"""Append Naiwa's M16 fishing clip and its rod, line and rain boot to a trusted GLB.

Run with Blender (or a Python interpreter with bpy):
    blender -b --factory-startup --python-exit-code 1 --python tools/add-naiwa-fishing.py -- source.glb output.glb
The app draws prop:fishing only during fishing, in [0.30, 7.55) seconds, and turns the
pet to its walking yaw so the rod points past the window's side. The line and boot hang
below the window top only past that side; the app measures that part as the clip's dip.
To change the clip in the shipped GLB, edit BEATS and run tools/rework-naiwa-shows.py.

Joints: the rod's grip rides hand.R; three new children of hand.R carry the telescoping
outer rod, the line (scaled along its length) and the boot. Feet and hips never move.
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

CLIP = 'fishing'
MATERIAL = 'prop:fishing'
VISIBLE = (.30, 7.55)
GRIP = .42        # Length of the rod's grip section, from the butt.
OUTER = .86       # Length of the telescoping outer section at full extension.
HAND_R, HAND_L = .035, .175  # Where each fist closes on the rod, from the butt.
BOOT = 1.35       # Boot scale over its modeled size.
RATE = 30         # glTF keys per second; LINEAR interpolation between them.

# Seconds; right wrist XYZ; rod pitch above level and yaw toward the pet's left (degrees);
# extension (0..1); line length; boot scale and swing; chest lean, head pitch and yaw
# (degrees; positive pitch looks down); left-hand and right-hand strength.
# glTF axes: +Y up, +Z forward, toward the window's side once the app turns the pet.
# The rod is held at the belly's right front; the left hand joins for the yank.
# Waiting glances, a false nibble that draws an eager lean, the real bite and the quick
# yank, a long look at the boot with a puzzled tilt and a jiggle, then a droop and stow.
# The line never runs longer than at the bite, so the dip below the sill is unchanged.
BEATS = (
    (0.00, -.37, 1.08, .53, 80., 0., .06, 0.,   0., 0.,   0., 0.,   0.,  0., 0.),
    (0.16, -.47, 1.00, .47, 80., 0., .06, 0.,   0., 0.,   0., 2.,  -4.,  0., .6),
    (0.30, -.53, .97,  .40, 80., 0., .06, 0.,   0., 0.,   0., 4.,  -6.,  0., 1.),   # Rod shows.
    (0.60, -.38, 1.02, .55, 45., 6., .45, 0.,   0., 0.,   1., 2.,  -2.,  0., 1.),
    (0.90, -.33, 1.04, .60, 22., 8., 1.,  0.,   0., 0.,   2., 4.,   0.,  0., 1.),
    (1.16, -.33, 1.04, .60, 20., 8., 1.,  1.30, 0., 0.,   2., 12.,  0.,  0., 1.),   # Line drops.
    (1.40, -.33, 1.04, .60, 19., 8., 1.,  1.95, 0., 0.,   2., 16.,  0.,  0., 1.),
    (1.90, -.33, 1.04, .60, 20., 8., 1.,  1.95, 0., 0.,   2., 16.,  0.,  0., 1.),   # Waiting.
    (2.30, -.33, 1.04, .60, 20., 8., 1.,  1.95, 0., 0.,   1., 13.,  8.,  0., 1.),
    (2.70, -.33, 1.04, .60, 20., 8., 1.,  1.95, 0., 0.,   1., 13., -6.,  0., 1.),
    (3.00, -.33, 1.04, .60, 20., 8., 1.,  1.95, 0., 0.,   2., 16.,  0.,  0., 1.),
    (3.10, -.33, 1.03, .60, 16., 8., 1.,  1.99, 0., 0.,   3., 18.,  0.,  0., 1.),   # Nibble?
    (3.20, -.33, 1.04, .60, 20., 8., 1.,  1.95, 0., 0.,   2., 16.,  0.,  0., 1.),
    (3.40, -.32, 1.04, .61, 22., 8., 1.,  1.93, 0., 0.,   5., 21.,  0.,  .4, 1.),   # Eager.
    (3.95, -.32, 1.04, .61, 21., 8., 1.,  1.93, 0., 0.,   5., 21.,  0.,  .4, 1.),
    (4.30, -.33, 1.04, .60, 20., 8., 1.,  1.95, 0., 0.,   1., 12.,  0.,  0., 1.),   # Nothing.
    (4.70, -.33, 1.04, .60, 20., 8., 1.,  1.95, 0., 0.,   2., 16.,  0.,  0., 1.),
    (4.82, -.33, 1.02, .61, 13., 8., 1.,  2.02, 0., 0.,   3., 19.,  0.,  0., 1.),   # Bite.
    (4.90, -.32, 1.03, .60, 16., 8., 1.,  2.00, 0., 0.,   2., 14.,  0.,  .5, 1.),
    (5.00, -.27, 1.10, .62, 32., 8., 1.,  .95,  1., 0.,   0., 0.,   0.,  .7, 1.),   # Yank.
    (5.14, -.22, 1.20, .61, 58., 8., 1.,  .48,  1., -14., -3., -14., 0.,  1., 1.),
    (5.36, -.22, 1.21, .61, 62., 8., 1.,  .46,  1., 11.,  -3., -18., -4., 1., 1.),  # Looks.
    (5.62, -.22, 1.20, .61, 60., 8., 1.,  .46,  1., -6.,  -2., -17., -6., 1., 1.),
    (5.92, -.22, 1.20, .61, 60., 8., 1.,  .46,  1., 3.,   -2., -16., 6.,  1., 1.),  # Tilt.
    (6.20, -.21, 1.22, .61, 63., 8., 1.,  .46,  1., -16., -3., -15., 4.,  1., 1.),  # Jiggle.
    (6.32, -.23, 1.19, .61, 58., 8., 1.,  .46,  1., 15.,  -3., -15., 4.,  1., 1.),
    (6.44, -.21, 1.22, .61, 63., 8., 1.,  .46,  1., -12., -3., -15., 4.,  1., 1.),
    (6.62, -.22, 1.20, .61, 60., 8., 1.,  .46,  1., 4.,   -2., -12., 0.,  1., 1.),
    (6.95, -.22, 1.20, .61, 60., 8., 1.,  .46,  1., 0.,   3.,  8.,   0.,  1., 1.),  # Droops.
    (7.12, -.36, 1.09, .58, 70., 4., .60, .30,  .85, 0.,  0., -6.,  -2.,  .3, 1.),
    (7.36, -.51, .99,  .47, 78., 0., .15, .15,  .65, 0.,  0., -2.,   0.,  0., 1.),
    (7.55, -.53, .97,  .40, 80., 0., .06, .12,  .6, 0.,   0., -1.,   0.,  0., 1.),   # Stowed.
    (7.72, -.46, 1.02, .47, 80., 0., .06, .12,  .6, 0.,   0., 0.,    0.,  0., .5),
    (7.90, -.37, 1.08, .53, 80., 0., .06, 0.,   0., 0.,   0., 0.,    0.,  0., 0.),
)


def frame(x, y, z):
    """A rotation whose columns are the given axes."""
    return Matrix((x, y, z)).transposed().to_quaternion()


def rod_frame(pitch, yaw):
    """Rod +Y points forward and up; rod +Z is level, toward the pet's left; +X is up."""
    p, w = math.radians(pitch), math.radians(yaw)
    along = Vector((math.sin(w)*math.cos(p), math.sin(p), math.cos(w)*math.cos(p)))
    side = Vector((0., 1., 0.)).cross(along).normalized()
    return frame(along.cross(side), along, side)


def grips():
    """Each hand joint's frame in rod space, like cola's grip on a can: hand X along the
    rod (the rig mirrors it between hands), the palm (hand Z) toward the rod, the
    fingers (hand Y) wrapping down around it. Right fist on the pet's right of the rod."""
    def fist(along, height, palm):
        x, z = Vector((0., along, 0.)), Vector((0., 0., palm))
        y = z.cross(x)
        wrist = Vector((0., height, 0.)) - z*.06 - y*.07
        return Matrix.LocRotScale(wrist, frame(x, y, z), None)
    return fist(1., HAND_R, 1.), fist(-1., HAND_L, -1.)


def poses(rig, beats):
    right, left = grips()
    rows = []
    for t, x, y, z, pitch, yaw, extend, line, boot, swing, lean, look, turn, support, hold in beats:
        keys = {}
        rig.turn(keys, 'spine', angles(lean, 0., 0.))
        orientation = rod_frame(pitch, yaw)
        rod = Matrix.LocRotScale(Vector((x, y, z)) - orientation @ right.translation, orientation, None)
        reach(rig, keys, 'R', rod @ right, hold)
        reach(rig, keys, 'L', rod @ left, support)
        rig.turn(keys, 'head', angles(look, turn, 0.))
        # The rod rides the solved hand, so it stays in the fist even while reaching.
        rod = rig.world(keys, 'hand.R') @ right.inverted()
        tip = rod @ Vector((0., GRIP + OUTER*extend, 0.))
        rows.append((keys, rod, tip, extend, line, boot, swing))
    return rows


def boot_mesh():
    """A chunky orange rain boot hanging from its pull loop at the origin; toe along +X.
    It is drawn at BOOT times this size so the small pet's catch still reads."""
    mesh = Mesh()
    orange, shade, rim, sole = (1., .40, .04, 1.), (.86, .27, .02, 1.), (1., .64, .26, 1.), (.24, .10, .05, 1.)
    squash = Matrix.Diagonal((1., 1., .82))
    shaft = mesh.lathe(((.072, -.03), (.088, -.06), (.090, -.24), (.092, -.27)),
                       orange, segments=8, colors=(rim, orange, orange), axis=squash)
    mesh.cap(shaft[0], (.35, .12, .03, 1.), up=True)
    # The foot: a box with a rounded toe, joined under the shaft, and a dark sole.
    x0, x1, y0, y1, w = -.09, .19, -.36, -.22, .074
    toe = [(x1 + .045*math.cos(a), y0 + (y1 - y0)*(.5 + .5*math.sin(a))) for a in
           (math.radians(d) for d in (-90, -45, 0, 45, 90))]
    outline = [(x0, y0), *toe, (x0, y1)]
    for z, flip in ((w, False), (-w, True)):
        ring = [Vector((px, py, z)) for px, py in outline]
        mesh.face(list(reversed(ring)) if not flip else ring, shade)
    for (ax, ay), (bx, by) in zip(outline, outline[1:] + outline[:1]):
        quad = (Vector((ax, ay, w)), Vector((bx, by, w)), Vector((bx, by, -w)), Vector((ax, ay, -w)))
        mesh.face(quad, sole if max(ay, by) <= y0 + .02 else orange)
    sole_box = [(x0 - .005, y0 - .03), (x1 + .05, y0 - .03), (x1 + .05, y0), (x0 - .005, y0)]
    for z, flip in ((w + .006, False), (-w - .006, True)):
        ring = [Vector((px, py, z)) for px, py in sole_box]
        mesh.face(list(reversed(ring)) if not flip else ring, sole)
    mesh.face([Vector((x0 - .005, y0 - .03, w + .006)), Vector((x0 - .005, y0 - .03, -w - .006)),
               Vector((x1 + .05, y0 - .03, -w - .006)), Vector((x1 + .05, y0 - .03, w + .006))], sole)
    return mesh


def rod_mesh():
    """Grip section in rod space (butt at the origin, +Y toward the tip)."""
    mesh = Mesh()
    handle, ferrule, cane = (.28, .14, .07, 1.), (.93, .74, .30, 1.), (.95, .68, .26, 1.)
    ring = mesh.lathe(((.054, -.05), (.055, .24), (.048, .30), (.044, .36), (.038, GRIP)),
                      handle, segments=6, colors=(handle, handle, ferrule, cane))
    mesh.cap(ring[0], handle, up=False)
    return mesh


def outer_mesh():
    """Outer section in its joint's space, +Y from the grip's end to the tip."""
    mesh = Mesh()
    cane, band = (.95, .68, .26, 1.), (.55, .30, .10, 1.)
    ring = mesh.lathe(((.034, -.02), (.033, .27), (.031, .30), (.028, .57), (.026, .60), (.021, OUTER)),
                      cane, segments=6, colors=(cane, band, cane, band, cane))
    mesh.cap(ring[-1], (.20, .10, .05, 1.), up=True)
    return mesh


def line_mesh():
    mesh = Mesh()
    white = (.97, .97, .93, 1.)
    mesh.lathe(((.013, 0.), (.013, -1.)), white, segments=4)
    return mesh


def animate(rig, beats, nodes):
    """Body keyframes, plus channels for the rod, line and boot joints (`nodes`, in that
    order) in hand.R's frame, for Writer.clip."""
    outer, line, boot = nodes
    rows = poses(rig, beats)
    moved = {key for keys, *_ in rows for key in keys}
    tracks = {key: [] for key in moved}
    outer_rows, line_rows, boot_rows = [], [], []
    point_toe = Quaternion((0., 1., 0.), math.radians(90.))   # Toe toward the pet.
    for keys, rod, tip, extend, length, scale, swing in rows:
        hand = rig.world(keys, 'hand.R')
        inverse = hand.inverted()
        outer_rows.append(inverse @ rod @ Matrix.Translation((0., GRIP, 0.))
                          @ Matrix.Diagonal((1., max(extend, .02), 1., 1.)))
        line_world = Matrix.LocRotScale(tip, Quaternion(), Vector((1., max(length, .001), 1.)))
        line_rows.append(inverse @ line_world)
        hang = Quaternion((1., 0., 0.), math.radians(swing)) @ point_toe
        boot_world = Matrix.LocRotScale(tip - Vector((0., length, 0.)), hang,
                                        Vector((max(scale*BOOT, .001),) * 3))
        boot_rows.append(inverse @ boot_world)
        for key in moved:
            tracks[key].append(keys.get(key, rig.base[key]))
    for (_, path), values in tracks.items():
        if path == 'rotation':
            for i in range(1, len(values)):
                if sum(a*b for a, b in zip(values[i], values[i-1])) < 0:
                    values[i] = tuple(-v for v in values[i])

    def trs(matrices):
        out = {'translation': [], 'rotation': [], 'scale': []}
        previous = None
        for m in matrices:
            location, rotation, scale = m.decompose()
            q = quat_xyzw(rotation)
            if previous and sum(a*b for a, b in zip(q, previous)) < 0:
                q = tuple(-v for v in q)
            previous = q
            out['translation'].append(tuple(location))
            out['rotation'].append(q)
            out['scale'].append(tuple(scale))
        return out

    extra = []
    for node, matrices in ((outer, outer_rows), (line, line_rows), (boot, boot_rows)):
        for path, values in trs(matrices).items():
            extra.append((node, path, values))
    return tracks, extra


def append_fishing(source):
    doc, original = RIG['GLB']['load_glb'](source)
    names = {a['name'] for a in doc['animations']}
    require({'idle', 'handkerchief'} <= names and CLIP not in names,
            'expected a Naiwa GLB with the M15 props and no fishing')
    rig = Rig(doc, original, 'idle')
    beats = list(hermite(BEATS, RATE))
    right, _ = grips()
    writer = Writer(doc, original)

    hand_bind = writer.bind('hand.R')
    rest_rod = right.inverted()                       # Rod frame in hand space.
    outer_rest = rest_rod @ Matrix.Translation((0., GRIP, 0.))
    outer, outer_joint, outer_bind = writer.add_joint('fishing.rod', 'hand.R', outer_rest)
    line_rest = rest_rod @ Matrix.Translation((0., GRIP + OUTER, 0.))
    line, line_joint, line_bind = writer.add_joint('fishing.line', 'hand.R', line_rest)
    boot, boot_joint, boot_bind = writer.add_joint('fishing.boot', 'hand.R',
                                                   line_rest @ Matrix.Translation((0., -.5, 0.)))
    tracks, extra = animate(rig, beats, (outer, line, boot))
    writer.clip(CLIP, rig, beats, tracks, extra)

    meshes = []
    grip = rod_mesh()
    positions, normals = grip.mapped(hand_bind @ rest_rod)
    meshes.append((positions, normals, grip.colors, [writer.joint('hand.R')] * len(positions), grip.indices))
    for mesh, bind, joint in ((outer_mesh(), outer_bind, outer_joint),
                              (line_mesh(), line_bind, line_joint),
                              (boot_mesh(), boot_bind, boot_joint)):
        p, n = mesh.mapped(bind)
        meshes.append((p, n, mesh.colors, [joint] * len(p), mesh.indices))
    positions, normals, colors, joints, indices = [], [], [], [], []
    for p, n, c, j, i in meshes:
        base = len(positions)
        positions += p
        normals += n
        colors += c
        joints += j
        indices += [base + k for k in i]
    writer.primitive(MATERIAL, positions, normals, colors, joints, indices, roughness=.6)
    return writer.finish()


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('source', type=Path)
    parser.add_argument('output', type=Path)
    argv = sys.argv[sys.argv.index('--') + 1:] if '--' in sys.argv else sys.argv[1:]
    args = parser.parse_args(argv)
    if args.source.resolve() == args.output.resolve():
        parser.error('source and output must be different files')
    args.output.write_bytes(append_fishing(args.source.read_bytes()))


if __name__ == '__main__':
    main()
