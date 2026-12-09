#!/usr/bin/env python3
"""Append Naiwa's handkerchief to a trusted GLB that already contains cola.

Use the existing Python environment with bpy:
    python3 -I tools/add-naiwa-handkerchief.py source.glb output.glb
Show prop:handkerchief only in handkerchief, in [0.34, 6.06) seconds.
To change the clip in the shipped GLB, edit BEATS and run tools/rework-naiwa-shows.py.
"""

import argparse
import math
from pathlib import Path
import runpy
import struct

import bpy  # Initializes mathutils in Blender's Python wheel.
from mathutils import Matrix, Quaternion, Vector


TOOLS = Path(__file__).resolve().parent
GLB = runpy.run_path(str(TOOLS / 'add-naiwa-poke.py'))
COLA = runpy.run_path(str(TOOLS / 'add-naiwa-cola.py'))
require = GLB['require']
angles, xyz_w, transform, solve_elbow = (
    COLA[name] for name in ('angles', 'quat_xyzw', 'transform', 'solve_elbow')
)
CLIP = 'handkerchief'
MATERIAL = 'prop:handkerchief'
HINGE = 'handkerchief.fold'
VISIBLE = (.34, 6.06)
MAX_JOINTS = 40
HALF = .174

# Seconds, cloth XYZ, cloth pitch/yaw/roll, fold, R/L engagement, head pitch/yaw/roll.
# glTF axes: +Y up, +Z forward. There is no root, spine, or lower-body motion.
# Wipe across the brow, back, and across again; hold the cloth in both hands and look at
# it with a tilt; fold it, pat it flat twice with the left hand, then tuck it away.
BEATS = (
    (0.,  -.36, 1.22, .63,   4, -18, 24,  52, 0., 0.,    0,  0,  0),
    (.16, -.37, 1.20, .66,   4, -18, 24,  52, .45, 0.,   5, -4, -3),
    (.34, -.37, 1.23, .70,   4, -18, 24,  52, 1., 0.,   11, -7, -4),
    (.62, -.37, 1.44, .72, -14, -14, 17,  19, 1., 0.,    9, -6, -4),
    (.90, -.37, 1.73, .67, -34, -17, 15,   9, 1., 0.,   14, -5, -4),
    (1.16,-.31, 1.99, .56, -53, -23, 14,   7, 1., 0.,   19, -5, -4),
    (1.46,-.23, 2.025,.55, -55, -12,  8,   7, 1., 0.,   22, -3, -2),  # Wipe across...
    (1.72,-.09, 2.04, .56, -55,  -4,  3,  11, 1., 0.,   23,  1,  1),
    (2.00,-.23, 2.025,.55, -55, -12,  8,   7, 1., 0.,   22, -2, -1),  # ...back...
    (2.26,-.31, 1.99, .56, -53, -23, 14,   7, 1., 0.,   20, -5, -3),
    (2.54,-.16, 2.03, .55, -55,  -8,  6,   8, 1., 0.,   23,  0,  0),  # ...and across again.
    (2.76,-.09, 2.04, .56, -55,  -4,  3,  11, 1., 0.,   23,  1,  1),
    (2.88,-.06, 2.015,.62, -49,  -1, -5,  17, 1., 0.,   21,  2,  1),
    (3.14,-.12, 1.78, .74, -21,  -4, -8,  13, 1., .22,  19,  1,  0),
    (3.42,-.13, 1.51, .76,   3,  -5,  1,   8, 1., .82,  22, -4, -2),
    (3.62,-.10, 1.47, .76,  11,  -3,  5,   8, 1., 1.,   24, -6, -3),  # Look at it.
    (4.10,-.10, 1.47, .76,  11,  -3,  5,   8, 1., 1.,   27, -2,  6),
    (4.30,-.09, 1.51, .67,  10,   2,  9,  36, 1., 1.,   24, -6, -3),
    (4.56,-.08, 1.51, .60,   4,  -1, 16, 141, 1., 1.,   22, -7, -3),  # Fold.
    (4.74,-.10, 1.48, .64,   9,  -6, 21, 171, 1., 1.,   20, -8, -4),
    (4.90,-.10, 1.48, .64,   9,  -6, 21, 171, 1., .55,  20, -8, -4),  # Pat it flat...
    (5.04,-.10, 1.48, .64,   9,  -6, 21, 171, 1., 1.,   21, -8, -4),
    (5.18,-.10, 1.48, .64,   9,  -6, 21, 171, 1., .55,  20, -8, -4),  # ...twice.
    (5.32,-.10, 1.48, .64,   9,  -6, 21, 171, 1., 1.,   21, -8, -4),
    (5.50,-.16, 1.43, .71,   9, -11, 24, 171, 1., .63,  16, -8, -4),
    (5.76,-.29, 1.31, .73,   6, -16, 25, 171, 1., .10,  12, -7, -3),
    (6.06,-.37, 1.23, .70,   4, -18, 24, 171, 1., 0.,    8, -5, -2),
    (6.24,-.37, 1.20, .66,   4, -18, 24, 171, .46, 0.,   3, -2, -1),
    (6.44,-.36, 1.22, .63,   4, -18, 24, 171, 0., 0.,    0,  0,  0),
)
RATE = 30  # glTF keys per second; LINEAR interpolation between them.


def sample_beats(beats=BEATS, rate=RATE):
    """Monotone Hermite controls, sampled at `rate` keys per second plus every beat."""
    times, *controls = zip(*beats)
    spans = [b - a for a, b in zip(times, times[1:])]
    tangents = []
    for values in controls:
        slopes = [(b - a) / h for a, b, h in zip(values, values[1:], spans)]
        derivatives = [0.]
        for a, b, h, k in zip(slopes, slopes[1:], spans, spans[1:]):
            w1, w2 = 2*k + h, k + 2*h
            derivatives.append((w1 + w2) / (w1/a + w2/b) if a*b > 0 else 0.)
        tangents.append(derivatives + [0.])
    for i, h in enumerate(spans):
        steps = math.ceil(h * rate - 1e-9)
        for j in range(steps):
            u = j / steps
            yield times[i] + u*h, *(
                (1-u)**2 * ((1+2*u)*v[i] + u*h*m[i])
                + u*u * ((3-2*u)*v[i+1] + (u-1)*h*m[i+1])
                for v, m in zip(controls, tangents)
            )
    yield beats[-1]


def fold_turn(degrees):
    # Fold the flap out toward the camera so it never sweeps through the belly.
    return Quaternion((0, 1, 0), -math.radians(degrees))


def hand_goal(side, cloth, fold):
    primary = side == 'R'
    local_contact = Vector((-.169, .081, .003) if primary else (.164, -.169, .004))
    fingertip = Vector((.022 if primary else -.021, .248, .015))
    if primary:
        along = Vector((.79, .30, .53)).normalized()
    else:
        # Approach the lower corner from underneath. The fingertip follows the
        # hinge precisely, but the hand does not flip with the moving panel.
        local_contact = fold_turn(fold) @ local_contact
        along = Vector((-.61, .68, .41)).lerp(Vector((-.23, .84, .49)), fold/171).normalized()
    palm = Vector((0, 0, 1)).cross(along).normalized()
    if not primary:
        palm.negate()
    rotation = Matrix((palm, along, palm.cross(along))).transposed().to_quaternion()
    return cloth @ transform(local_contact - rotation @ fingertip, rotation)


GRIP = hand_goal('R', Matrix.Identity(4), 0.)


def animate(doc, idle, beats):
    ids = {node['name']: i for i, node in enumerate(doc['nodes'])}
    parents = {child: i for i, n in enumerate(doc['nodes']) for child in n.get('children', [])}
    world = {}

    def world_idle(i):
        if i not in world:
            x, y, z, w = idle[i, 'rotation']
            local = Matrix.LocRotScale(Vector(idle[i, 'translation']), Quaternion((w, x, y, z)),
                                       Vector(idle[i, 'scale']))
            world[i] = world_idle(parents[i]) @ local if i in parents else local
        return world[i]

    spine, head = (world_idle(ids[name]).to_quaternion() for name in ('spine', 'head'))
    animated = {}

    def key(name, rotation, at_idle=False):
        target = ids[name], 'rotation'
        rows = animated.setdefault(target, [])
        row = idle[target] if at_idle else xyz_w(rotation.normalized())
        if rows and sum(a*b for a, b in zip(rows[-1], row)) < 0:
            row = tuple(-v for v in row)
        rows.append(row)

    for _, *v in beats:
        key('head', spine.inverted() @ angles(*v[-3:]) @ head, not any(v[-3:]))
    for side, grasp_index, sign in (('R', 7, -1), ('L', 8, 1)):
        names = [f'{joint}.{side}' for joint in ('collar', 'upper_arm', 'forearm', 'hand')]
        joints = [world_idle(ids[name]) for name in names]
        rotations = [m.to_quaternion() for m in joints]
        anchor, start, joint, end = (m.translation for m in joints)
        lengths = (joint - start).length, (end - joint).length
        for t, *v in beats:
            strength = v[grasp_index]
            goal = hand_goal(side, transform(Vector(v[:3]), angles(*v[3:6])), v[6])
            wanted = end.lerp(goal.translation, strength)
            collar = Quaternion().slerp((end-anchor).rotation_difference(wanted-anchor), .66)
            offset, span = collar @ (start-anchor), wanted-anchor
            if (span-offset).length > sum(lengths)-.012:
                reach = min(1., ((span-offset).length - sum(lengths) + .012) / .045)
                collar = Quaternion().slerp(offset.rotation_difference(span), reach) @ collar
            shoulder = anchor + collar @ (start-anchor)
            pole = (joint-start).lerp(Vector((sign*.75, -.44, -.21)), strength*.70)
            elbow, wrist = solve_elbow(shoulder, wanted, *lengths, pole)
            require((wrist-wanted).length <= .001, f'{side} grasp out of reach at {t:.3f} s')
            solved = (collar @ rotations[0],
                      (joint-start).rotation_difference(elbow-shoulder) @ rotations[1],
                      (end-joint).rotation_difference(wrist-elbow) @ rotations[2],
                      rotations[3].slerp(goal.to_quaternion(), strength))
            previous = spine
            for name, q in zip(names, solved):
                key(name, previous.inverted() @ q, strength == 0.)
                previous = q
    return animated, ids['hand.R']


def make_cloth():
    """Two thin panels share an exact hinge line; their outer rim is blue."""
    positions, normals, colors, folded, indices = [], [], [], [], []
    navy = (.022, .16, .47, 1.)
    sky = (.17, .51, .84, 1.)
    white = (.86, .93, 1., 1.)
    shade = (.70, .82, .91, 1.)
    grid = (-HALF, -.150, -.136, 0., .136, .150, HALF)
    thickness = .005

    def point(x, y, z):
        # Lift one corner out of the cloth plane without introducing a second joint.
        lift = .060 * (max(0., x)/HALF)**3 * (max(0., y)/HALF)**3
        return Vector((x - .017*lift/.060, y - .019*lift/.060, z + lift))

    def face(points, color, flap):
        # Tapered rim quads meeting the crease have only three unique corners.
        corners = []
        for p in points:
            if p not in corners:
                corners.append(p)
        a, b, c = corners[:3]
        normal = (b-a).cross(c-a).normalized()
        first = len(positions)
        positions.extend(corners)
        normals.extend([normal] * len(corners))
        colors.extend([color] * len(corners))
        # Duplicate crease corners stay on the hinge axis as their normals turn.
        folded.extend([flap] * len(corners))
        for i in range(1, len(corners)-1):
            indices.extend((first, first+i, first+i+1))

    for i, (x0, x1) in enumerate(zip(grid, grid[1:])):
        for j, (y0, y1) in enumerate(zip(grid, grid[1:])):
            xy = ((x0, y0), (x1, y0), (x1, y1), (x0, y1))
            # Taper thickness to zero on the shared crease to avoid a dark gap.
            front, back = ([point(x, y, z if x else 0.) for x, y in xy]
                           for z in (thickness/2, -thickness/2))
            flap = x0 >= 0.
            band = min(i, j, 5-i, 5-j)
            for a, b, c in ((0, 1, 2), (0, 2, 3)):
                face((front[a], front[b], front[c]), (navy, sky, white)[band], flap)
                face((back[c], back[b], back[a]), (navy, sky, shade)[band], flap)
            for k, edge in enumerate((j == 0, i == 5, j == 5, i == 0)):
                if edge:
                    l = (k+1) % 4
                    face((front[l], front[k], back[k], back[l]), navy, flap)
    return positions, normals, colors, folded, indices


def append_handkerchief(source):
    doc, original = GLB['load_glb'](source)
    animations = {a['name']: a for a in doc['animations']}
    materials = doc['materials']
    names = {m.get('name') for m in materials}
    require('idle' in animations and 'cola' in animations and 'prop:cola' in names,
            'source must contain Naiwa idle and cola')
    require(CLIP not in animations and MATERIAL not in names
            and all(n.get('name') != HINGE for n in doc['nodes']), 'handkerchief already present')
    model, = (n for n in doc['nodes'] if 'mesh' in n and 'skin' in n)
    skin = doc['skins'][model['skin']]
    mesh = doc['meshes'][model['mesh']]
    hinge_joint = len(skin['joints'])
    require(hinge_joint < MAX_JOINTS, f'skin would exceed {MAX_JOINTS} joints')
    blob = bytearray(original)

    def accessor(rows, kind, component=5126, *, target=None, bounds=False):
        offset = len(blob)
        fmt = '<' + {5121: 'B', 5123: 'H', 5126: 'f'}[component] * len(rows[0])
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
            columns = list(zip(*struct.iter_unpack(fmt, blob[offset:offset+length])))
            acc.update(min=list(map(min, columns)), max=list(map(max, columns)))
        doc['bufferViews'].append(view)
        doc['accessors'].append(acc)
        return len(doc['accessors']) - 1

    first_key = GLB['first_key']
    idle, tracks = {}, {}
    for channel in animations['idle']['channels']:
        target = channel['target']
        key = (target['node'], target['path'])
        sampler = animations['idle']['samplers'][channel['sampler']]
        require(key not in idle and first_key(doc, original, sampler['input']) == (0.,)
                and sampler.get('interpolation', 'LINEAR') in {'LINEAR', 'STEP'}, 'unexpected idle layout')
        idle[key] = first_key(doc, original, sampler['output'])
        tracks[key] = (target, sampler['output'])

    beats = list(sample_beats())
    animated, hand = animate(doc, idle, beats)
    require(animated.keys() <= tracks.keys(), 'missing idle tracks')
    primary_joint = skin['joints'].index(hand)
    old_bind = doc['accessors'][skin['inverseBindMatrices']]
    view = doc['bufferViews'][old_bind['bufferView']]
    require(old_bind['componentType'] == 5126 and old_bind['type'] == 'MAT4'
            and old_bind['count'] == hinge_joint and view['buffer'] == 0
            and 'sparse' not in old_bind, 'unexpected inverse bind layout')
    offset = view.get('byteOffset', 0) + old_bind.get('byteOffset', 0)
    stride = view.get('byteStride', 64)
    rows = [original[offset+i*stride:offset+i*stride+64] for i in range(hinge_joint)]
    inverse_hand = Matrix(list(struct.iter_unpack('<4f', rows[primary_joint]))).transposed()
    cloth_bind = inverse_hand.inverted() @ GRIP.inverted()
    normal_bind = cloth_bind.to_3x3().inverted().transposed()
    hinge = len(doc['nodes'])
    location, orientation, _ = GRIP.inverted().decompose()
    doc['nodes'].append({'name': HINGE, 'translation': list(location), 'rotation': xyz_w(orientation)})
    doc['nodes'][hand].setdefault('children', []).append(hinge)
    skin['joints'].append(hinge)
    # Copy old inverse-bind bytes verbatim; only the skin's accessor reference changes.
    inverse_hinge = cloth_bind.inverted().transposed()
    bind_offset = len(blob)
    for row in rows:
        blob.extend(row)
    blob.extend(struct.pack('<16f', *(v for col in inverse_hinge for v in col)))
    bind_view = len(doc['bufferViews'])
    doc['bufferViews'].append({'buffer': 0, 'byteOffset': bind_offset, 'byteLength': len(blob)-bind_offset})
    skin['inverseBindMatrices'] = len(doc['accessors'])
    doc['accessors'].append({'bufferView': bind_view, 'componentType': 5126,
                             'count': hinge_joint+1, 'type': 'MAT4'})

    fixed_time = accessor([(0.,)], 'SCALAR', bounds=True)
    moving_time = accessor([(b[0],) for b in beats], 'SCALAR', bounds=True)
    clip = {'name': CLIP, 'channels': [], 'samplers': []}

    def channel(target, output, time):
        clip['channels'].append({'sampler': len(clip['samplers']), 'target': target})
        clip['samplers'].append({'input': time, 'output': output, 'interpolation': 'LINEAR'})

    for key, (target, output) in tracks.items():
        acc = doc['accessors'][output]
        if key in animated:
            channel(target, accessor(animated[key], acc['type']), moving_time)
        else:
            if acc['count'] != 1:
                output = len(doc['accessors'])
                doc['accessors'].append({k: v for k, v in acc.items() if k not in {'min', 'max'}} | {'count': 1})
            channel(target, output, fixed_time)
    fold_keys = [xyz_w((orientation @ fold_turn(b[7])).normalized()) for b in beats]
    channel({'node': hinge, 'path': 'rotation'}, accessor(fold_keys, 'VEC4'), moving_time)
    doc['animations'].append(clip)

    positions, normals, colors, folded, indices = make_cloth()
    attrs = {
        'POSITION': accessor([cloth_bind @ p for p in positions], 'VEC3', target=34962, bounds=True),
        'NORMAL': accessor([(normal_bind @ n).normalized() for n in normals], 'VEC3', target=34962),
        'COLOR_0': accessor(colors, 'VEC4', target=34962),
        'JOINTS_0': accessor([(hinge_joint if f else primary_joint, 0, 0, 0) for f in folded],
                             'VEC4', 5121, target=34962),
        'WEIGHTS_0': accessor([(1., 0., 0., 0.)]*len(positions), 'VEC4', target=34962),
    }
    mesh['primitives'].append({'attributes': attrs, 'material': len(materials),
                               'indices': accessor([(i,) for i in indices], 'SCALAR', 5123, target=34963)})
    materials.append({'name': MATERIAL, 'pbrMetallicRoughness': {'metallicFactor': 0, 'roughnessFactor': .92}})
    doc['buffers'][0]['byteLength'] = len(blob)
    output = GLB['dump_glb'](doc, blob)
    require(len(output) <= 1_500_000, 'GLB exceeds 1.5 MB')
    return output


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('source', type=Path)
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    if args.source.resolve() == args.output.resolve() or (args.output.exists() and args.source.samefile(args.output)):
        parser.error('source and output must be different files')
    args.output.write_bytes(append_handkerchief(args.source.read_bytes()))


if __name__ == '__main__':
    main()
