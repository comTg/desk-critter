#!/usr/bin/env python3
"""Append M15.4 to a trusted Naiwa GLB, without re-exporting prior assets.

Use the existing Blender Python environment (bpy + mathutils):
    python3 -I tools/add-naiwa-fan.py source.glb output.glb
Draw the prop:fan primitive only during fan, in [0.28, 6.18) seconds.
To change the clip in the shipped GLB, edit BEATS and run tools/rework-naiwa-shows.py.
"""

import argparse
import math
from pathlib import Path
import runpy
import struct

import bpy  # Initializes mathutils when using Blender's Python wheel.
from mathutils import Matrix, Quaternion, Vector


TOOLS = Path(__file__).resolve().parent
GLB = runpy.run_path(str(TOOLS / 'add-naiwa-poke.py'))
COLA = runpy.run_path(str(TOOLS / 'add-naiwa-cola.py'))
angles, transform, solve_elbow, quat_xyzw = (
    COLA[key] for key in ('angles', 'transform', 'solve_elbow', 'quat_xyzw')
)
require = GLB['require']
MATERIAL = 'prop:fan'
CLIP = 'fan'
HINGE = 'fan.spread'
MAX_JOINTS = 40
VISIBLE = (.28, 6.18)
FOLDED = .11

# Seconds; world pivot XYZ; pitch/yaw/roll; grasp; opening; head pitch/yaw/roll.
# glTF axes: +Y up, +Z forward. Positive pitch brings the fan's top outwards.
# Two slow strokes with the face tipped up into the breeze, a hot flurry of three quick
# ones, a breather, one last big stroke, then two taps on the belly.
BEATS = (
    (0.,   -.51, .93, .52,  0, -12, 27, 0., 0.,  0,  0,  0),
    (.15,  -.51, .92, .52,  0, -12, 27, .60, 0., 5, -5, -3),
    (.28,  -.51, .93, .55,  0, -12, 27, 1., 0., 8, -8, -3),
    (.54,  -.56, 1.08,.64, -7, -10, 17, 1., 0., 4, -9, -2),
    (.84,  -.53, 1.14,.70,  4, -17,  9, 1., 1., 2, -9, -2),
    (1.08, -.52, 1.13,.73, 32, -19, 13, 1., 1., 1, -6, -1),
    (1.48, -.46, 1.15,.63,-12,  -7, -6, 1., 1., -4, -3,  4),  # Slow stroke.
    (1.88, -.52, 1.13,.73, 33, -19, 13, 1., 1., -2, -5, -1),
    (2.28, -.46, 1.15,.63,-13,  -7, -6, 1., 1., -6, -2,  5),  # Second slow stroke.
    (2.60, -.52, 1.13,.73, 30, -18, 12, 1., 1., -2, -4,  0),
    (2.76, -.47, 1.15,.65, -6,  -8, -4, 1., 1.,  0, -3,  2),  # Too hot: quick strokes.
    (2.92, -.52, 1.13,.73, 30, -18, 12, 1., 1.,  0, -4,  0),
    (3.08, -.47, 1.15,.65, -6,  -8, -4, 1., 1.,  1, -3,  2),
    (3.24, -.52, 1.13,.73, 30, -18, 12, 1., 1.,  1, -4,  0),
    (3.40, -.47, 1.15,.65, -6,  -8, -4, 1., 1.,  2, -3,  2),
    (3.76, -.50, 1.14,.69, 12, -13,  4, 1., 1.,  4, -5,  0),  # A breather.
    (4.26, -.50, 1.14,.69, 12, -13,  4, 1., 1., -3, -5,  3),
    (4.70, -.46, 1.15,.63,-13,  -7, -6, 1., 1., -6, -2,  5),  # One last big stroke.
    (5.02, -.53, 1.10,.67,  4, -11, 15, 1., 1.,  4, -6, -2),
    (5.26, -.53, 1.04,.60,  4,  -8, -8, 1., 0.,  7, -7, -3),
    (5.44, -.43, .91, .622, 0, 16,-112,1., 0.,  9, -3, -3),  # Belly tap...
    (5.58, -.47, .94, .56,  4,   3,-41, 1., 0.,  8, -5, -2),
    (5.74, -.43, .91, .622, 0, 16,-112,1., 0.,  9, -3, -3),  # ...and another.
    (5.88, -.47, .94, .56,  4,   3,-41, 1., 0.,  8, -5, -2),
    (6.18, -.51, .93, .55,  0, -12, 27, 1., 0.,  4, -6, -2),
    (6.44, -.51, .93, .52,  0, -12, 27, 0., 0.,  0,  0,  0),
)
RATE = 30  # glTF keys per second; LINEAR interpolation between them.


def sample_beats(beats=BEATS, rate=RATE):
    # Zero velocity at the reversals, with enough samples to keep the IK arc
    # smooth under glTF's LINEAR quaternion interpolation.
    for a, b in zip(beats, beats[1:]):
        span = b[0] - a[0]
        steps = math.ceil(rate * span - 1e-9)
        for i in range(steps):
            u = i / steps
            ease = u*u*(3 - 2*u)
            yield (a[0] + u*span, *(x + ease*(y - x) for x, y in zip(a[1:], b[1:])))
    yield beats[-1]


def grip_in_fan():
    # Hand transform in fan coordinates. Local hand +Y runs across the shaft
    # from the wrist; the pivot is above the fist, not at the wrist.
    along = Vector((.58, -.10, .81)).normalized()
    normal = Vector((0, 1, 0)).cross(along).normalized()
    rotation = Matrix((along.cross(normal), along, normal)).transposed().to_quaternion()
    return transform(Vector((-.089, -.152, -.123)), rotation)


def animate(doc, sit, beats, grip):
    ids = {node.get('name'): i for i, node in enumerate(doc['nodes'])}
    parents = {child: i for i, n in enumerate(doc['nodes']) for child in n.get('children', [])}

    def world(i):
        x, y, z, w = sit[i, 'rotation']
        local = Matrix.LocRotScale(Vector(sit[i, 'translation']), Quaternion((w, x, y, z)),
                                   Vector(sit[i, 'scale']))
        return world(parents[i]) @ local if i in parents else local

    names = ('collar.R', 'upper_arm.R', 'forearm.R', 'hand.R')
    arm = [world(ids[name]) for name in names]
    rotations = [m.to_quaternion() for m in arm]
    anchor, start, joint, end = (m.translation for m in arm)
    upper, lower = (joint - start).length, (end - joint).length
    spine, head = (world(ids[name]).to_quaternion() for name in ('spine', 'head'))
    tracks = {}

    def key(name, q, at_sit):
        k = (ids[name], 'rotation')
        rows = tracks.setdefault(k, [])
        row = sit[k] if at_sit else quat_xyzw(q.normalized())
        if rows and sum(a*b for a, b in zip(row, rows[-1])) < 0:
            row = tuple(-v for v in row)
        rows.append(row)

    for t, *v in beats:
        key('head', spine.inverted() @ angles(*v[-3:]) @ head, not any(v[-3:]))
        strength = v[6]
        goal = transform(Vector(v[:3]), angles(*v[3:6])) @ grip
        wanted = end.lerp(goal.translation, strength)
        # Follow a little with the collar, then solve elbow and wrist without
        # changing the seated waist, spine, off arm, or lower body.
        turn = Quaternion().slerp((end - anchor).rotation_difference(wanted - anchor), .60)
        offset, span = turn @ (start - anchor), wanted - anchor
        reach = min(1., max(0., ((span - offset).length - upper - lower + .012) / .045))
        turn = Quaternion().slerp(offset.rotation_difference(span), reach) @ turn
        shoulder = anchor + turn @ (start - anchor)
        pole = (joint - start).lerp(Vector((-.74, -.53, -.08)), strength*.60)
        elbow, wrist = solve_elbow(shoulder, wanted, upper, lower, pole)
        require(strength < 1 or (wrist - wanted).length <= .001, f'fan grasp out of reach at {t:.3f} s')
        solved = (turn @ rotations[0],
                  (joint - start).rotation_difference(elbow - shoulder) @ rotations[1],
                  (end - joint).rotation_difference(wrist - elbow) @ rotations[2],
                  rotations[3].slerp(goal.to_quaternion(), strength))
        previous = spine
        for name, rotation in zip(names, solved):
            key(name, previous.inverted() @ rotation, strength == 0)
            previous = rotation
    return tracks, ids['hand.R']


def geometry():
    positions, normals, colors, spread, indices = [], [], [], [], []
    wood = (.16, .055, .028, 1.)
    bevel = (.29, .104, .040, 1.)
    pin = (.94, .46, .09, 1.)
    paper = ((.88, .134, .042, 1.), (.98, .212, .054, 1.))
    reverse = ((.71, .086, .029, 1.), (.82, .142, .036, 1.))
    rim = (1., .35, .077, 1.)

    def face(points, color, opens):
        points = list(map(Vector, points))
        a, b, c = points[:3]
        n = (b - a).cross(c - a).normalized()
        first = len(positions)
        positions.extend(points)
        normals.extend([n] * len(points))
        colors.extend([color] * len(points))
        spread.extend([opens] * len(points))
        for i in range(1, len(points) - 1):
            indices.extend((first, first + i, first + i + 1))

    def polar(r, a, z):
        return (r*math.sin(a), r*math.cos(a), z)

    # Corrugated paper, orange edging, and contrasting short ribs. The single
    # hinge joint squeezes this leaf along X into the fixed guard's silhouette.
    sector = math.radians(66)
    cuts = [-sector + 2*sector*i/14 for i in range(15)]

    def leaf(i, radius, z):
        return polar(radius, cuts[i], z + (-1)**i*.008)

    for i in range(len(cuts) - 1):
        j = i + 1
        for z, colorside in ((.012, paper), (-.012, reverse)):
            for lower, upper, color in ((.17, .435, colorside[i % 2]), (.435, .465, rim)):
                quad = (leaf(i, lower, z), leaf(j, lower, z), leaf(j, upper, z), leaf(i, upper, z))
                face(quad if z > 0 else reversed(quad), color, True)
        for r, flip in ((.17, False), (.465, True)):
            quad = (leaf(i, r, -.012), leaf(j, r, -.012), leaf(j, r, .012), leaf(i, r, .012))
            face(reversed(quad) if flip else quad, rim, True)
    for i in (0, len(cuts) - 1):
        quad = (leaf(i, .17, -.012), leaf(i, .465, -.012), leaf(i, .465, .012), leaf(i, .17, .012))
        face(reversed(quad) if i == 0 else quad, rim, True)

    for i in range(0, len(cuts), 2):
        a = cuts[i]
        length = .463 if i in (0, len(cuts) - 1) else .295
        w = .024 if length > .3 else .016
        for z in (.023, -.023):
            quad = ((-.015, -.018, z), (.015, -.018, z), polar(length, a+w, z), polar(length, a-w, z))
            face(quad if z > 0 else reversed(quad), wood, True)

    # Fixed short hand grip and a central guard; neither compresses or slides
    # as the paper opens. Small gilded pivot caps read even at pet scale.
    profile = ((-.231, .023, .017), (-.215, .038, .028), (.00, .041, .030),
               (.065, .037, .030), (.205, .019, .020), (.228, .012, .015))
    rings = [[(rx*math.cos(i*math.tau/8), y, rz*math.sin(i*math.tau/8)) for i in range(8)]
             for y, rx, rz in profile]
    for low, high in zip(rings, rings[1:]):
        for i in range(8):
            j = (i+1) % 8
            face((low[i], high[i], high[j], low[j]), bevel if i in (0, 3) else wood, False)
    face(rings[0], wood, False)
    face(reversed(rings[-1]), bevel, False)
    for z in (.031, -.031):
        cap = [(.026*math.cos(i*math.tau/8), .026*math.sin(i*math.tau/8), z) for i in range(8)]
        face(cap if z > 0 else reversed(cap), pin, False)
    return positions, normals, colors, spread, indices


def float_rows(doc, blob, index, kind, width):
    acc = doc['accessors'][index]
    view = doc['bufferViews'][acc['bufferView']]
    start = view.get('byteOffset', 0) + acc.get('byteOffset', 0)
    stride, count = view.get('byteStride', 4*width), acc['count']
    require(acc['type'] == kind and acc['componentType'] == 5126 and 'sparse' not in acc
            and view['buffer'] == 0 and stride >= 4*width and count > 0
            and start + (count-1)*stride + 4*width <= min(len(blob), view.get('byteOffset', 0) + view['byteLength']),
            f'expected dense float {kind} accessor')
    rows = [struct.unpack_from('<' + 'f'*width, blob, start + i*stride) for i in range(count)]
    require(all(math.isfinite(x) for row in rows for x in row), f'non-finite {kind} accessor')
    return rows


def append_fan(source):
    doc, original = GLB['load_glb'](source)
    clips = {a['name']: a for a in doc['animations']}
    require({'sit', 'cola'} <= clips.keys() and CLIP not in clips, 'expected sit and cola, but no fan clip')
    materials = {m.get('name') for m in doc['materials']}
    require('prop:cola' in materials and MATERIAL not in materials, 'expected prop:cola, but no prop:fan')
    require(all(n.get('name') != HINGE for n in doc['nodes']), 'fan joint already exists')
    model, = (n for n in doc['nodes'] if 'mesh' in n and 'skin' in n)
    skin = doc['skins'][model['skin']]
    require(len(skin['joints']) < MAX_JOINTS, f'fan would exceed the shared {MAX_JOINTS}-joint limit')
    mesh = doc['meshes'][model['mesh']]
    blob = bytearray(original)

    def accessor(rows, kind, component=5126, *, target=None, bounds=False):
        offset = len(blob)
        fmt = '<' + {5121: 'B', 5123: 'H', 5126: 'f'}[component]*len(rows[0])
        for row in rows:
            blob.extend(struct.pack(fmt, *row))
        length = len(blob) - offset
        blob.extend(b'\0' * (-length % 4))
        view = {'buffer': 0, 'byteOffset': offset, 'byteLength': length}
        if target is not None:
            view['target'] = target
        acc = {'bufferView': len(doc['bufferViews']), 'componentType': component,
               'count': len(rows), 'type': kind}
        if bounds:
            columns = list(zip(*struct.iter_unpack(fmt, blob[offset:offset + length])))
            acc.update(min=list(map(min, columns)), max=list(map(max, columns)))
        doc['bufferViews'].append(view)
        doc['accessors'].append(acc)
        return len(doc['accessors']) - 1

    # Take the authored *last* keys rather than idle, bind pose, or a numeric
    # approximation of sitting. Every unedited track stays at that value.
    sit = {}
    for channel in clips['sit']['channels']:
        target = channel['target']
        k = target['node'], target['path']
        sampler = clips['sit']['samplers'][channel['sampler']]
        require(k not in sit and k[1] in {'translation', 'rotation', 'scale'}
                and sampler.get('interpolation', 'LINEAR') in {'STEP', 'LINEAR'}, 'unexpected sit track')
        kind, width = ('VEC4', 4) if k[1] == 'rotation' else ('VEC3', 3)
        sit[k] = float_rows(doc, original, sampler['output'], kind, width)[-1]

    beats = list(sample_beats())
    grip = grip_in_fan()
    tracks, hand = animate(doc, sit, beats, grip)
    ibms = float_rows(doc, original, skin['inverseBindMatrices'], 'MAT4', 16)
    require(len(ibms) == len(skin['joints']), 'inverse bind matrix count differs from joint count')
    hand_index = skin['joints'].index(hand)
    hand_ibm = Matrix([ibms[hand_index][i:i + 4] for i in range(0, 16, 4)]).transposed()
    # The new child is at the pivot in the hand's frame. Its bind-space X
    # axis lines up with the fan, so scaling local X folds only the paper/ribs.
    local = grip.inverted()
    bind = hand_ibm.inverted() @ local
    hinge_ibm = bind.inverted()
    ibms.append(tuple(x for column in hinge_ibm.transposed() for x in column))
    hinge_index, hinge_node = len(skin['joints']), len(doc['nodes'])
    skin['joints'].append(hinge_node)
    skin['inverseBindMatrices'] = accessor(ibms, 'MAT4')
    doc['nodes'][hand].setdefault('children', []).append(hinge_node)
    doc['nodes'].append({'name': HINGE, 'translation': tuple(local.translation),
                         'rotation': quat_xyzw(local.to_quaternion())})

    fixed_time = accessor([(0.,)], 'SCALAR', bounds=True)
    moving_time = accessor([(t,) for t, *_ in beats], 'SCALAR', bounds=True)
    clip = {'name': CLIP, 'channels': [], 'samplers': []}

    def track(node, path, rows, time):
        output = accessor(rows, 'VEC4' if path == 'rotation' else 'VEC3')
        clip['channels'].append({'sampler': len(clip['samplers']), 'target': {'node': node, 'path': path}})
        clip['samplers'].append({'input': time, 'output': output, 'interpolation': 'LINEAR'})

    for k, value in sit.items():
        moving = k in tracks
        track(*k, tracks[k] if moving else [value], moving_time if moving else fixed_time)
    track(hinge_node, 'scale', [(FOLDED + (1 - FOLDED)*b[8], 1., 1.) for b in beats], moving_time)
    doc['animations'].append(clip)

    p, n, color, opens, indices = geometry()
    normal = bind.to_3x3().inverted().transposed()
    attrs = {
        'POSITION': accessor([bind @ v for v in p], 'VEC3', target=34962, bounds=True),
        'NORMAL': accessor([(normal @ v).normalized() for v in n], 'VEC3', target=34962),
        'COLOR_0': accessor(color, 'VEC4', target=34962),
        'JOINTS_0': accessor([(hinge_index if f else hand_index, 0, 0, 0) for f in opens],
                             'VEC4', 5121, target=34962),
        'WEIGHTS_0': accessor([(1., 0., 0., 0.)]*len(p), 'VEC4', target=34962),
    }
    mesh['primitives'].append({'attributes': attrs, 'material': len(doc['materials']),
                               'indices': accessor([(i,) for i in indices], 'SCALAR', 5123, target=34963)})
    doc['materials'].append({'name': MATERIAL, 'pbrMetallicRoughness': {'metallicFactor': 0.,
                                                                       'roughnessFactor': .7}})
    doc['buffers'][0]['byteLength'] = len(blob)
    output = GLB['dump_glb'](doc, blob)
    require(len(output) <= 1_500_000, 'GLB exceeds 1.5 MB')
    return output


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('source', type=Path)
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    if args.source.resolve() == args.output.resolve() or (args.output.exists() and args.output.samefile(args.source)):
        parser.error('source and output must be different files')
    args.output.write_bytes(append_fan(args.source.read_bytes()))


if __name__ == '__main__':
    main()
