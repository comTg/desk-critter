#!/usr/bin/env python3
"""Append Naiwa's umbrella to a trusted GLB, without re-exporting it.

Use the existing Python environment with bpy:
    python3 -I tools/add-naiwa-umbrella.py source.glb output.glb
Show prop:umbrella only during umbrella, in [0.32, 7.04) seconds of the 7.40 s clip.
The rain scene (tools/add-naiwa-scenes.py) borrows the right arm and canopy from this
clip: keep the opening up to 1.52 s, and the closing from 6.20 s on, in step with it.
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
require = GLB['require']
angles, transform, solve_elbow, quat_xyzw = (
    COLA[key] for key in ('angles', 'transform', 'solve_elbow', 'quat_xyzw')
)
CLIP = 'umbrella'
MATERIAL = 'prop:umbrella'
CANOPY = 'umbrella.canopy'
VISIBLE = (.32, 7.04)
MAX_JOINTS = 40  # src/animation.rs
CROWN = Vector((0, 1.37, 0))  # In handle space, +Y follows the shaft.

# Time, grip XYZ, shaft pitch/yaw/roll, grip strength, openness,
# left-wrist XYZ, reach strength, and head pitch/yaw/roll. +Z faces forward.
# Open, look up at the sky, hold a hand out for rain, sway under the canopy, try the
# rain once more with a puzzled tilt, then fold it away.
BEATS = (
    (0.,  -.49, 1.12, .63,  2, -4, 36, 0., 0.,   .72, 1.41, .35, 0.,    0,   0,  0),
    (.16, -.50, 1.12, .65,  2, -4, 36, .55, 0.,  .72, 1.41, .35, 0.,    5,  -5, -2),
    (.32, -.51, 1.13, .67,  2, -4, 36, 1., 0.,   .72, 1.41, .35, 0.,    9,  -9, -3),
    (.58, -.64, 1.25, .65,  1, -2, 19, 1., 0.,   .72, 1.41, .35, 0.,    2, -11, -2),
    (.79, -.61, 1.40, .59, -3, -2, -9, 1., .06,  .72, 1.41, .35, 0.,   -8, -10, -3),
    (1.04,-.58, 1.40, .54, -4,  5,-17, 1., 1.,   .72, 1.41, .35, 0.,  -17,  -6, -4),
    (1.19,-.57, 1.36, .54, -5,  6,-16, 1., 1.,   .72, 1.41, .35, 0.,  -23,  -4, -4),
    (1.52,-.57, 1.36, .54, -5,  6,-16, 1., 1.,   .72, 1.41, .35, 0.,  -24,  -2, -3),  # Sky.
    (1.90,-.56, 1.37, .55, -3,  5,-15, 1., 1.,   .75, 1.41, .40, .32, -19,   4, -2),
    (2.40,-.56, 1.38, .55, -2,  6,-16, 1., 1.,   .79, 1.49, .43, 1.,   -1,  19,  6),  # Rain?
    (2.90,-.57, 1.39, .56, -1,  8,-17, 1., 1.,   .80, 1.53, .42, 1.,    5,  23,  8),
    (3.30,-.58, 1.39, .56, -2,  6,-17, 1., 1.,   .79, 1.48, .43, 1.,    8,  20,  7),
    (3.60,-.59, 1.40, .57, -3,  3,-15, 1., 1.,   .76, 1.42, .43, .52,  -6,   3,  2),
    (3.85,-.58, 1.40, .55, -4,  5,-17, 1., 1.,   .72, 1.41, .35, 0.,   -8,   0,  0),
    (4.25,-.58, 1.40, .55, -4,  5,-11, 1., 1.,   .72, 1.41, .35, 0.,   -6,   2,  7),  # Sway.
    (4.70,-.58, 1.40, .55, -4,  5,-22, 1., 1.,   .72, 1.41, .35, 0.,   -6,  -2, -7),
    (5.15,-.58, 1.40, .55, -4,  5,-11, 1., 1.,   .72, 1.41, .35, 0.,   -6,   2,  7),
    (5.55,-.58, 1.40, .55, -4,  5,-17, 1., 1.,   .76, 1.43, .43, .55,  -2,  12,  3),
    (5.85,-.58, 1.40, .55, -4,  6,-17, 1., 1.,   .79, 1.50, .43, 1.,    4,  20,  9),  # Still dry.
    (6.20,-.59, 1.40, .57, -3,  3,-15, 1., 1.,   .76, 1.42, .43, .52,  -6,   3,  2),
    (6.36,-.61, 1.39, .59, -3,  1, -8, 1., .81,  .72, 1.41, .35, .12,-10,  -8, -3),
    (6.58,-.64, 1.32, .63,  0, -2, 14, 1., 0.,   .72, 1.41, .35, 0.,    1, -10, -4),
    (6.83,-.56, 1.18, .66,  2, -4, 29, 1., 0.,   .72, 1.41, .35, 0.,    6,  -9, -3),
    (7.04,-.51, 1.13, .67,  2, -4, 36, 1., 0.,   .72, 1.41, .35, 0.,    7,  -6, -2),
    (7.21,-.50, 1.12, .65,  2, -4, 36, .45, 0.,  .72, 1.41, .35, 0.,    3,  -3, -1),
    (7.40,-.49, 1.12, .63,  2, -4, 36, 0., 0.,   .72, 1.41, .35, 0.,    0,   0,  0),
)
RATE = 30  # glTF keys per second; LINEAR interpolation between them.


def sample_beats(beats=BEATS, rate=RATE):
    """Bake slope-limited cubic controls; include each exact authored beat."""
    times, *controls = zip(*beats)
    spans = [b - a for a, b in zip(times, times[1:])]
    tangents = []
    for values in controls:
        slopes = [(b - a) / h for a, b, h in zip(values, values[1:], spans)]
        tangents.append([0., *(2*a*b/(a+b) if a*b > 0 else 0.
                               for a, b in zip(slopes, slopes[1:])), 0.])
    for i, h in enumerate(spans):
        steps = math.ceil(h * rate - 1e-9)
        for j in range(steps):
            u = j / steps
            yield (times[i] + u*h, *(
                (1-u)**2 * ((1+2*u)*v[i] + u*h*m[i])
                + u*u * ((3-2*u)*v[i+1] + (u-1)*h*m[i+1])
                for v, m in zip(controls, tangents)
            ))
    yield beats[-1]


def grip_in_umbrella():
    # Local hand Y runs toward the fingers. The hand crosses the shaft, and
    # its thumb points up the shaft; the wrist is behind the contact patch.
    along = Vector((.52, -.08, .85)).normalized()
    normal = Vector((0, 1, 0)).cross(along).normalized()
    basis = Matrix((along.cross(normal), along, normal)).transposed()
    return transform(Vector((-.103, -.024, -.155)), basis.to_quaternion())


def canopy_scale(openness):
    # Collapse around the hub, not around the hand. Positive scales preserve
    # winding and leave a clearly visible gathered skirt around the shaft.
    radial = .135 + .865*openness
    return (radial, 1.95 - .95*openness, radial)


def animate(doc, idle, beats):
    ids = {n['name']: i for i, n in enumerate(doc['nodes']) if 'name' in n}
    parent = {child: i for i, n in enumerate(doc['nodes']) for child in n.get('children', [])}

    def world(i):
        x, y, z, w = idle[i, 'rotation']
        local = Matrix.LocRotScale(idle[i, 'translation'], Quaternion((w, x, y, z)), idle[i, 'scale'])
        return world(parent[i]) @ local if i in parent else local

    spine, head = (world(ids[n]).to_quaternion() for n in ('spine', 'head'))
    grip = grip_in_umbrella()
    animated = {}

    def rotation_key(name, q, at_idle):
        key = (ids[name], 'rotation')
        rows = animated.setdefault(key, [])
        row = idle[key] if at_idle else quat_xyzw(q.normalized())
        if rows and sum(a*b for a, b in zip(row, rows[-1])) < 0:
            row = tuple(-v for v in row)
        rows.append(row)

    for _, *v in beats:
        rotation_key('head', spine.inverted() @ angles(*v[-3:]) @ head, not any(v[-3:]))

    for side in ('R', 'L'):
        names = [f'{name}.{side}' for name in ('collar', 'upper_arm', 'forearm', 'hand')]
        mats = [world(ids[name]) for name in names]
        rotations = [m.to_quaternion() for m in mats]
        anchor, start, joint, end = (m.translation for m in mats)
        lengths = (joint - start).length, (end - joint).length
        for t, *v in beats:
            if side == 'R':
                goal = transform(Vector(v[:3]), angles(*v[3:6])) @ grip
                target, palm, strength = goal.translation, goal.to_quaternion(), v[6]
                elbow_pole = Vector((-.75, -.52, -.20))
            else:
                target, strength = Vector(v[8:11]), v[11]
                fingers = Vector((.65, .20, .74)).normalized()
                thumb = fingers.cross(Vector((0, 1, 0))).normalized()
                palm = Matrix((thumb, fingers, thumb.cross(fingers))).transposed().to_quaternion()
                elbow_pole = Vector((.40, -.77, -.08))
            wanted = end.lerp(target, strength)
            turn = Quaternion().slerp((end - anchor).rotation_difference(wanted - anchor), .66)
            offset, span = turn @ (start - anchor), wanted - anchor
            over = (span - offset).length - sum(lengths) + .012
            if over > 0:
                turn = Quaternion().slerp(offset.rotation_difference(span), min(1., over/.045)) @ turn
            shoulder = anchor + turn @ (start - anchor)
            pole = (joint - start).lerp(elbow_pole, strength*.70)
            elbow, wrist = solve_elbow(shoulder, wanted, *lengths, pole)
            require(strength < .9999 or (wrist-wanted).length < .001,
                    f'{side} hand out of reach at {t:.3f} s')
            solved = (turn @ rotations[0],
                      (joint-start).rotation_difference(elbow-shoulder) @ rotations[1],
                      (end-joint).rotation_difference(wrist-elbow) @ rotations[2],
                      rotations[3].slerp(palm, strength))
            previous = spine
            for name, q in zip(names, solved):
                rotation_key(name, previous.inverted() @ q, strength == 0)
                previous = q
    return animated, ids['hand.R']


def make_umbrella():
    positions, normals, colors, groups, indices = [], [], [], [], []
    olive = (.28, .32, .095, 1.)
    olive_edge = (.36, .39, .117, 1.)
    dark = (.15, .19, .059, 1.)
    cream = (.99, .81, .43, 1.)
    cream_light = (1., .89, .59, 1.)
    cream_under = (.85, .67, .32, 1.)

    def face(points, color, group):
        points = list(map(Vector, points))
        a, b, c = points[:3]
        normal = (b-a).cross(c-a).normalized()
        first = len(positions)
        positions.extend(points)
        normals.extend([normal]*len(points))
        colors.extend([color]*len(points))
        groups.extend([group]*len(points))
        for i in range(1, len(points)-1):
            indices.extend((first, first+i, first+i+1))

    def tube(path, radii, color):
        rings = []
        for i, (point, radius) in enumerate(zip(path, radii)):
            tangent = Vector(path[min(i+1, len(path)-1)]) - Vector(path[max(0, i-1)])
            u, v = Vector((0, 0, 1)), tangent.normalized().cross(Vector((0, 0, 1)))
            rings.append([Vector(point) + radius*(u*math.cos(a) + v*math.sin(a))
                          for a in (math.tau*j/8 for j in range(8))])
        for low, high in zip(rings, rings[1:]):
            for i in range(8):
                j = (i+1) % 8
                face((low[i], low[j], high[j], high[i]), color, 0)
        face(reversed(rings[0]), color, 0)
        face(rings[-1], color, 0)

    # One continuous J handle, with a thicker lower grip over the slim shaft.
    tube([(0, .10, 0), (0, CROWN.y+.038, 0)], [.018, .012], dark)
    tube([(0, .155, 0), (0, .12, 0), (0, -.185, 0), (.018, -.25, 0),
          (.066, -.283, 0), (.119, -.282, 0), (.166, -.254, 0), (.184, -.208, 0),
          (.184, -.173, 0)], [.031, .040, .039, .039, .038, .037, .037, .035, .021], olive)

    # Two rounded lobes along X, pinched along their shared central seam.
    # Low ridges between alternating panels also read as gathers when folded.
    segments = 24

    def ring(fraction, y, edge=0.):
        result = []
        for i in range(segments):
            a = math.tau*i/segments
            lobes = 1.0 - .16*math.sin(a)**2 - .24*math.sin(a)**16
            r = fraction*(lobes - .018*(i % 2))
            result.append(CROWN + Vector((.80*r*math.cos(a),
                                          y + edge*(.045*math.sin(a)**6 - .010*(i % 2)),
                                          .75*r*math.sin(a))))
        return result

    rings = [ring(.55, -.084, .45), ring(.935, -.238, 1.), ring(1., -.274, 1.),
             ring(.995, -.291, 1.), ring(.928, -.254, 1.), ring(.55, -.101, .45)]
    for i in range(segments):
        j = (i+1) % segments
        face((CROWN, rings[0][j], rings[0][i]), cream_light if (i//2)%2 else cream, 1)
        for k, (outer, inner) in enumerate(zip(rings, rings[1:])):
            color = (cream_light if (i//2)%2 else cream, olive_edge, olive,
                     olive, cream_under)[k]
            face((outer[i], outer[j], inner[j], inner[i]), color, 1)
        face((CROWN-Vector((0, .017, 0)), rings[-1][i], rings[-1][j]), cream_under, 1)
    return positions, normals, colors, groups, indices


def append_umbrella(source):
    doc, original = GLB['load_glb'](source)
    require(not any(a.get('name') == CLIP for a in doc['animations'])
            and not any(m.get('name') == MATERIAL for m in doc['materials'])
            and not any(n.get('name') == CANOPY for n in doc['nodes']), 'umbrella already present')
    idle_clip, = (a for a in doc['animations'] if a.get('name') == 'idle')
    model, = (n for n in doc['nodes'] if 'mesh' in n and 'skin' in n)
    skin = doc['skins'][model['skin']]
    mesh = doc['meshes'][model['mesh']]
    joint_count = len(skin['joints'])
    require(joint_count < MAX_JOINTS, f'umbrella needs 1 free joint (limit {MAX_JOINTS})')
    blob = bytearray(original)

    def accessor(rows, kind, component=5126, *, target=None, bounds=False):
        offset = len(blob)
        fmt = '<' + {5121: 'B', 5123: 'H', 5126: 'f'}[component]*len(rows[0])
        for row in rows:
            blob.extend(struct.pack(fmt, *row))
        size = len(blob) - offset
        blob.extend(b'\0' * (-size % 4))
        view = {'buffer': 0, 'byteOffset': offset, 'byteLength': size}
        if target is not None:
            view['target'] = target
        acc = {'bufferView': len(doc['bufferViews']), 'componentType': component,
               'count': len(rows), 'type': kind}
        if bounds:
            columns = list(zip(*struct.iter_unpack(fmt, blob[offset:offset+size])))
            acc.update(min=list(map(min, columns)), max=list(map(max, columns)))
        doc['bufferViews'].append(view)
        doc['accessors'].append(acc)
        return len(doc['accessors']) - 1

    idle, idle_tracks = {}, {}
    for channel in idle_clip['channels']:
        target = channel['target']
        key = (target['node'], target['path'])
        sampler = idle_clip['samplers'][channel['sampler']]
        first_key = GLB['first_key']
        require(key not in idle and first_key(doc, original, sampler['input']) == (0.,)
                and sampler.get('interpolation', 'LINEAR') in {'LINEAR', 'STEP'}, 'unexpected idle layout')
        idle[key] = first_key(doc, original, sampler['output'])
        idle_tracks[key] = (target, sampler['output'])

    beats = list(sample_beats())
    animated, hand = animate(doc, idle, beats)
    require(animated.keys() <= idle_tracks.keys(), 'missing idle tracks')
    hand_joint = skin['joints'].index(hand)
    acc = doc['accessors'][skin['inverseBindMatrices']]
    view = doc['bufferViews'][acc['bufferView']]
    start = view.get('byteOffset', 0) + acc.get('byteOffset', 0)
    end = start + 64*joint_count
    require(acc['componentType'] == 5126 and acc['type'] == 'MAT4' and view['buffer'] == 0
            and view.get('byteStride', 64) == 64 and 'sparse' not in acc and acc['count'] >= joint_count
            and end <= min(len(original), view.get('byteOffset', 0) + view['byteLength']),
            'unexpected inverse bind layout')
    matrices = list(struct.iter_unpack('<16f', original[start:end]))
    hand_inv = Matrix([matrices[hand_joint][i:i+4] for i in range(0, 16, 4)]).transposed()
    prop_to_hand = grip_in_umbrella().inverted()
    hub = prop_to_hand @ Matrix.Translation(CROWN)
    canopy_inv = hub.inverted() @ hand_inv
    matrices.append(tuple(v for col in canopy_inv.col for v in col))
    skin['inverseBindMatrices'] = accessor(matrices, 'MAT4')
    canopy = len(doc['nodes'])
    doc['nodes'][hand].setdefault('children', []).append(canopy)
    doc['nodes'].append({'name': CANOPY, 'translation': list(hub.translation),
                         'rotation': quat_xyzw(hub.to_quaternion().normalized())})
    skin['joints'].append(canopy)

    fixed_time = accessor([(0.,)], 'SCALAR', bounds=True)
    moving_time = accessor([(t,) for t, *_ in beats], 'SCALAR', bounds=True)
    clip = {'name': CLIP, 'channels': [], 'samplers': []}

    def track(target, time, output):
        clip['channels'].append({'sampler': len(clip['samplers']), 'target': target})
        clip['samplers'].append({'input': time, 'output': output, 'interpolation': 'LINEAR'})

    for key, (target, output) in idle_tracks.items():
        acc = doc['accessors'][output]
        if key in animated:
            track(target, moving_time, accessor(animated[key], acc['type']))
        else:
            if acc['count'] != 1:
                output = len(doc['accessors'])
                doc['accessors'].append({k: v for k, v in acc.items() if k not in {'min', 'max'}} | {'count': 1})
            track(target, fixed_time, output)
    track({'node': canopy, 'path': 'scale'}, moving_time,
          accessor([canopy_scale(row[8]) for row in beats], 'VEC3'))
    doc['animations'].append(clip)

    positions, normals, colors, groups, indices = make_umbrella()
    bind = hand_inv.inverted() @ prop_to_hand
    normal = bind.to_3x3().inverted().transposed()
    attrs = {
        'POSITION': accessor([bind @ p for p in positions], 'VEC3', target=34962, bounds=True),
        'NORMAL': accessor([(normal @ n).normalized() for n in normals], 'VEC3', target=34962),
        'COLOR_0': accessor(colors, 'VEC4', target=34962),
        'JOINTS_0': accessor([(joint_count if g else hand_joint, 0, 0, 0) for g in groups],
                             'VEC4', 5121, target=34962),
        'WEIGHTS_0': accessor([(1., 0., 0., 0.)]*len(positions), 'VEC4', target=34962),
    }
    mesh['primitives'].append({'attributes': attrs, 'material': len(doc['materials']),
                               'indices': accessor([(i,) for i in indices], 'SCALAR', 5123, target=34963)})
    doc['materials'].append({'name': MATERIAL, 'pbrMetallicRoughness': {'metallicFactor': 0,
                                                                       'roughnessFactor': .74}})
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
    args.output.write_bytes(append_umbrella(args.source.read_bytes()))


if __name__ == '__main__':
    main()
