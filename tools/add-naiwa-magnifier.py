#!/usr/bin/env python3
"""Append the magnifier to an existing Naiwa GLB that already has cola.

Run with Blender or the existing Python environment with bpy:
    python -I tools/add-naiwa-magnifier.py source.glb output.glb
    blender -b --factory-startup --python-exit-code 1 --python tools/add-naiwa-magnifier.py -- source.glb output.glb
Show prop:magnifier only during magnifier, in [0.36, 5.92) seconds.
To change the clip in the shipped GLB, edit BEATS and run tools/rework-naiwa-shows.py.
"""

import argparse
import math
from pathlib import Path
import runpy
import struct
import sys

import bpy  # Initializes mathutils when using Blender's Python wheel.
from mathutils import Matrix, Quaternion, Vector


TOOLS = Path(__file__).resolve().parent
GLB = runpy.run_path(str(TOOLS / 'add-naiwa-poke.py'))
COLA = runpy.run_path(str(TOOLS / 'add-naiwa-cola.py'))
angles, transform, solve_elbow = (COLA[key] for key in ('angles', 'transform', 'solve_elbow'))
require = GLB['require']
MATERIAL = 'prop:magnifier'
CLIP = 'magnifier'
VISIBLE = (.36, 5.92)

# Time, lens XYZ, lens pitch/yaw/roll, grasp, head pitch/yaw/roll.
# glTF axes: +Y up, +Z forward. The reveal and stow share a flank pose.
# A slow sweep out and back, a stop as if something turned up, a close look with small
# scrutinizing shifts, one more sweep, then two deliberate nods.
BEATS = (
    (0.,  -.31, 1.50, .66,  0, -14, 27, 0.,   0,  0,  0),
    (.16, -.31, 1.48, .66,  0, -14, 27, .50, 5, -6, -3),
    (.36, -.31, 1.49, .69,  0, -14, 27, 1.,  9, -7, -3),
    (.62, -.35, 1.71, .71,  1, -12, 10, 1.,  3, -9, -4),
    (.92, -.41, 1.95, .70,  4, -12,  1, 1.,  9,-11, -4),
    (1.12,-.50, 1.94, .70, 10, -23,  9, 1., 13,-19, -6),
    (1.62,-.29, 1.95, .72, 13,  10,-11, 1., 15,  6,  3),  # Slow sweep.
    (2.12,-.49, 1.94, .70, 14, -21, 10, 1., 17,-18, -5),
    (2.42,-.42, 1.94, .71, 13, -10,  4, 1., 16, -9, -2),  # Something there.
    (2.62,-.40, 1.95, .71, 13, -10,  4, 1., 16, -9, -2),
    (2.92,-.37, 1.86, .74, 19,  -8,  2, 1., 22, -7, -1),  # A closer look.
    (3.20,-.33, 1.86, .74, 20,  -2, -2, 1., 22, -2,  1),
    (3.46,-.40, 1.86, .74, 19, -12,  5, 1., 21,-10, -2),
    (3.72,-.36, 1.86, .74, 20,  -5,  0, 1., 22, -5,  0),
    (4.02,-.36, 1.86, .74, 20,  -5,  0, 1., 22, -5,  0),
    (4.30,-.29, 1.93, .72, 15,  10,-10, 1., 18,  8,  3),  # One more sweep.
    (4.62,-.39, 1.88, .71, 11,  -7,  2, 1.,  0, -4, -2),
    (4.82,-.39, 1.81, .73,  6,  -9, 10, 1., 25, -5, -1),  # Deliberate nod...
    (5.00,-.39, 1.86, .72,  9,  -8,  6, 1.,  2, -4, -2),
    (5.20,-.39, 1.81, .73,  6,  -9, 10, 1., 25, -5, -1),  # ...and another.
    (5.40,-.38, 1.77, .72,  4, -10, 14, 1.,  6, -6, -2),
    (5.70,-.34, 1.60, .70,  2, -12, 23, 1., 10, -8, -3),
    (5.92,-.31, 1.49, .69,  0, -14, 27, 1.,  5, -4, -2),
    (6.10,-.31, 1.48, .66,  0, -14, 27, .35, 2, -2, -1),
    (6.28,-.31, 1.50, .66,  0, -14, 27, 0.,   0,  0,  0),
)
RATE = 30  # glTF keys per second; LINEAR interpolation between them.


def sample_beats(beats=BEATS, rate=RATE):
    """Monotone cubic interpolation per scalar control; include all authored beats."""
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
            yield (times[i] + u*h, *(
                (1-u)**2 * ((1+2*u)*v[i] + u*h*m[i])
                + u*u * ((3-2*u)*v[i+1] + (u-1)*h*m[i+1])
                for v, m in zip(controls, tangents)
            ))
    yield beats[-1]


def grip_in_prop():
    # Palm crosses the handle, with the right thumb up; the wrist sits
    # left and behind the contact patch, not on the handle's centre line.
    along = Vector((.58, -.10, .81)).normalized()
    thumb = Vector((0, 1, 0))
    normal = thumb.cross(along).normalized()
    return transform(Vector((-.107, -.343, -.239)),
                     Matrix((along.cross(normal), along, normal)).transposed().to_quaternion())


def animate(doc, idle, beats):
    ids = {node['name']: i for i, node in enumerate(doc['nodes'])}
    parent = {child: i for i, n in enumerate(doc['nodes']) for child in n.get('children', [])}

    def world(i):
        x, y, z, w = idle[i, 'rotation']
        local = Matrix.LocRotScale(Vector(idle[i, 'translation']), Quaternion((w, x, y, z)),
                                   Vector(idle[i, 'scale']))
        return world(parent[i]) @ local if i in parent else local

    names = ('collar.R', 'upper_arm.R', 'forearm.R', 'hand.R')
    joints = [world(ids[n]) for n in names]
    rotations = [m.to_quaternion() for m in joints]
    anchor, start, joint, end = (m.translation for m in joints)
    lengths = (joint - start).length, (end - joint).length
    spine, head = (world(ids[name]).to_quaternion() for name in ('spine', 'head'))
    grip = grip_in_prop()
    animated = {}

    def rotation_key(name, q, at_idle):
        key = (ids[name], 'rotation')
        rows = animated.setdefault(key, [])
        row = idle[key] if at_idle else COLA['quat_xyzw'](q.normalized())
        if rows and sum(a*b for a, b in zip(row, rows[-1])) < 0:
            row = tuple(-v for v in row)
        rows.append(row)

    for t, *v in beats:
        rotation_key('head', spine.inverted() @ angles(*v[-3:]) @ head, not any(v[-3:]))
        strength = v[6]
        goal = transform(Vector(v[:3]), angles(*v[3:6])) @ grip
        wanted = end.lerp(goal.translation, strength)
        collar_turn = Quaternion().slerp((end - anchor).rotation_difference(wanted - anchor), .66)
        offset, span = collar_turn @ (start - anchor), wanted - anchor
        if (span - offset).length > sum(lengths) - .012:
            reach = min(1., ((span - offset).length - sum(lengths) + .012) / .045)
            collar_turn = Quaternion().slerp(offset.rotation_difference(span), reach) @ collar_turn
        shoulder = anchor + collar_turn @ (start - anchor)
        pole = (joint - start).lerp(Vector((-.75, -.44, -.21)), strength*.70)
        elbow, wrist = solve_elbow(shoulder, wanted, *lengths, pole)
        require(strength < 1 or (wrist - wanted).length <= .001, f'grasp out of reach at {t:.3f} s')
        solved = (collar_turn @ rotations[0],
                  (joint - start).rotation_difference(elbow - shoulder) @ rotations[1],
                  (end - joint).rotation_difference(wrist - elbow) @ rotations[2],
                  rotations[3].slerp(goal.to_quaternion(), strength))
        previous = spine
        for name, q in zip(names, solved):
            rotation_key(name, previous.inverted() @ q, strength == 0)
            previous = q
    return animated, ids['hand.R']


def make_magnifier():
    positions, normals, colors, indices = [], [], [], []
    honey = (.92, .48, .065, 1.)
    rim_light = (1., .66, .145, 1.)
    rim_shadow = (.59, .275, .040, 1.)
    lens = (.28, .67, .82, 1.)
    glint = (.81, .99, 1., 1.)
    dark = (.17, .095, .048, 1.)
    dark_cap = (.25, .14, .062, 1.)

    def face(points, color):
        points = list(map(Vector, points))
        a, b, c = points[:3]
        normal = (b-a).cross(c-a).normalized()
        first = len(positions)
        positions.extend(points)
        normals.extend([normal] * len(points))
        colors.extend([color] * len(points))
        for i in range(1, len(points)-1):
            indices.extend((first, first+i, first+i+1))

    def circle(radius, z):
        return [(radius*math.cos(a), radius*math.sin(a), z)
                for a in (math.tau*i/16 for i in range(16))]

    # Profile order provides outward winding on the outer wall and into the
    # opening on the inner wall. The lens itself is opaque vertex colour.
    profile = ((.152, -.036, honey), (.184, -.036, rim_shadow),
               (.204, -.022, rim_shadow), (.204, .025, honey),
               (.189, .043, rim_light), (.153, .043, rim_light),
               (.147, .024, honey), (.147, -.016, rim_shadow))
    rings = [circle(r, z) for r, z, _ in profile]
    for k, outer in enumerate(rings):
        inner = rings[(k+1) % len(rings)]
        for i in range(len(outer)):
            j = (i+1) % len(outer)
            face((outer[i], outer[j], inner[j], inner[i]), profile[k][2])
    face(circle(.149, .008), lens)
    face(reversed(circle(.149, -.009)), (.22, .54, .68, 1.))
    # One diagonal reflection with tapered ends, slightly above the disc.
    face(((-.109, .029, .010), (.068, .112, .010), (.018, .124, .010),
          (-.096, .073, .010)), glint)
    face(((-.109, .029, -.011), (-.096, .073, -.011), (.018, .124, -.011),
          (.068, .112, -.011)), (.61, .87, .95, 1.))

    def handle_ring(radius, y):
        return [(radius*math.cos(a), y, radius*.83*math.sin(a))
                for a in (math.tau*i/8 for i in range(8))]

    shaft = ((.034, -.443, dark_cap), (.046, -.423, dark), (.036, -.258, dark),
             (.048, -.238, honey), (.041, -.193, rim_light), (.031, -.183, rim_shadow))
    rings = [handle_ring(r, y) for r, y, _ in shaft]
    for k, (low, high) in enumerate(zip(rings, rings[1:])):
        for i in range(len(low)):
            j = (i+1) % len(low)
            face((low[i], high[i], high[j], low[j]), shaft[k][2])
    face(rings[0], dark_cap)
    face(reversed(rings[-1]), honey)
    return positions, normals, colors, indices


def append_hand_prop(source, *, clip_name, material, beats, animate_pose, grip, geometry):
    """Append one idle-based clip and one rigid primitive using the existing skin."""
    doc, original = GLB['load_glb'](source)
    animations = {a['name']: a for a in doc['animations']}
    require('idle' in animations and clip_name not in animations, 'unexpected source animations')
    require(all(m.get('name') != material for m in doc['materials']), 'prop material already present')
    model, = (n for n in doc['nodes'] if 'mesh' in n and 'skin' in n)
    skin = doc['skins'][model['skin']]
    mesh = doc['meshes'][model['mesh']]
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

    idle, idle_tracks = {}, {}
    for channel in animations['idle']['channels']:
        target = channel['target']
        key = (target['node'], target['path'])
        sampler = animations['idle']['samplers'][channel['sampler']]
        first_key = GLB['first_key']
        require(key not in idle and first_key(doc, original, sampler['input']) == (0.,)
                and sampler.get('interpolation', 'LINEAR') in {'LINEAR', 'STEP'}, 'unexpected idle layout')
        idle[key] = first_key(doc, original, sampler['output'])
        idle_tracks[key] = (target, sampler['output'])

    animated, hand = animate_pose(doc, idle, beats)
    require(animated.keys() <= idle_tracks.keys(), 'missing idle tracks')
    fixed_time = accessor([(0.,)], 'SCALAR', bounds=True)
    moving_time = accessor([(t,) for t, *_ in beats], 'SCALAR', bounds=True)
    clip = {'name': clip_name, 'channels': [], 'samplers': []}
    for key, (target, output) in idle_tracks.items():
        acc = doc['accessors'][output]
        if key in animated:
            output = accessor(animated[key], acc['type'])
            time = moving_time
        else:
            if acc['count'] != 1:
                output = len(doc['accessors'])
                doc['accessors'].append({k: v for k, v in acc.items() if k not in {'min', 'max'}} | {'count': 1})
            time = fixed_time
        clip['channels'].append({'sampler': len(clip['samplers']), 'target': target})
        clip['samplers'].append({'input': time, 'output': output, 'interpolation': 'LINEAR'})
    doc['animations'].append(clip)

    joint = skin['joints'].index(hand)
    acc = doc['accessors'][skin['inverseBindMatrices']]
    view = doc['bufferViews'][acc['bufferView']]
    require(acc['componentType'] == 5126 and acc['type'] == 'MAT4' and view['buffer'] == 0
            and view.get('byteStride', 64) == 64 and 'sparse' not in acc, 'unexpected inverse bind layout')
    offset = view.get('byteOffset', 0) + acc.get('byteOffset', 0) + 64*joint
    inverse_bind = Matrix([struct.unpack_from('<4f', original, offset + 16*i) for i in range(4)]).transposed()
    bind = inverse_bind.inverted() @ grip.inverted()
    normal = bind.to_3x3().inverted().transposed()
    positions, normals, colors, indices = geometry
    attrs = {
        'POSITION': accessor([bind @ p for p in positions], 'VEC3', target=34962, bounds=True),
        'NORMAL': accessor([(normal @ n).normalized() for n in normals], 'VEC3', target=34962),
        'COLOR_0': accessor(colors, 'VEC4', target=34962),
        'JOINTS_0': accessor([(joint, 0, 0, 0)]*len(positions), 'VEC4', 5121, target=34962),
        'WEIGHTS_0': accessor([(1., 0., 0., 0.)]*len(positions), 'VEC4', target=34962),
    }
    mesh['primitives'].append({'attributes': attrs, 'material': len(doc['materials']),
                               'indices': accessor([(i,) for i in indices], 'SCALAR', 5123, target=34963)})
    doc['materials'].append({'name': material, 'pbrMetallicRoughness': {'metallicFactor': 0,
                                                                       'roughnessFactor': .58}})
    doc['buffers'][0]['byteLength'] = len(blob)
    output = GLB['dump_glb'](doc, blob)
    require(len(output) <= 1_500_000, 'GLB exceeds 1.5 MB')
    return output


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('source', type=Path)
    parser.add_argument('output', type=Path)
    argv = sys.argv[sys.argv.index('--') + 1:] if '--' in sys.argv else sys.argv[1:]
    args = parser.parse_args(argv)
    source = args.source.read_bytes()
    doc, _ = GLB['load_glb'](source)
    require(any(a['name'] == 'cola' for a in doc['animations'])
            and any(m.get('name') == 'prop:cola' for m in doc['materials']), 'source must preserve cola')
    args.output.write_bytes(append_hand_prop(source, clip_name=CLIP, material=MATERIAL,
                                              beats=list(sample_beats()), animate_pose=animate,
                                              grip=grip_in_prop(), geometry=make_magnifier()))


if __name__ == '__main__':
    main()
