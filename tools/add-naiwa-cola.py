#!/usr/bin/env python3
"""Append Naiwa's cola clip and its hand-skinned can to a trusted M13 GLB.

Run with Blender or the existing Python environment with bpy:
    python -I tools/add-naiwa-cola.py source.glb output.glb
    blender -b --factory-startup --python-exit-code 1 --python tools/add-naiwa-cola.py -- source.glb output.glb
The source must already contain poke and peek, but not cola. Its original
buffer and all existing animations/mesh primitives are preserved in place.
The viewer must only show material prop:cola in [0.28, 6.76) seconds of cola.
To change the clip in the shipped GLB, edit BEATS and run tools/rework-naiwa-shows.py.
"""

import argparse
import math
from pathlib import Path
import runpy
import struct
import sys

import bpy  # Initializes mathutils when run with Blender's Python wheel.
from mathutils import Matrix, Quaternion, Vector


MATERIAL = "prop:cola"
HEIGHT = .422  # Roughly a fifth of Naiwa's height.
RADIUS = .165
# Time, can XYZ, pitch/yaw/roll, primary/support grasp, head pitch/yaw/roll.
# glTF coordinates: +Y up, +Z forward. Positive head pitch looks down.
# A long first drink with two gulps, the quick fizz recoil, a puzzled look at the can
# from both sides, a careful second sip, then a contented "ahh" before stowing.
BEATS = (
    (0.00, -.35, 1.16, .61,   5,  10, 16, 0, 0,    0,  0,  0),
    (0.12, -.35, 1.16, .64,   5,  10, 16, .45, 0,  3, -3, -2),
    (0.28, -.36, 1.18, .685,   4,   8, 13, 1, 0,    9, -8, -4),  # Reveal at the flank.
    (0.52, -.24, 1.24, .72,   1,   5,  8, 1, .18, 12, -8, -4),
    (0.78, -.07, 1.38, .69,  -7,   2,  3, 1, .84, 11, -4, -2),
    (0.98, -.02, 1.51, .61, -21,   0,  1, 1, 1,    7, -1,  0),
    (1.26, -.01, 1.685,.582,-40,   0,  0, 1, 1,    5,  0,  0),  # First drink.
    (1.56, -.01, 1.705,.577,-44,   0,  0, 1, 1,    3,  0,  0),
    (1.74, -.01, 1.695,.580,-43,   0,  0, 1, 1,    5,  0,  0),  # Gulp.
    (1.92, -.01, 1.705,.577,-45,   0,  0, 1, 1,    2,  0,  0),
    (2.10, -.01, 1.695,.580,-43,   0,  0, 1, 1,    5,  0,  0),  # Gulp.
    (2.30, -.01, 1.705,.574,-42,   0,  0, 1, 1,    3,  0,  0),
    (2.42, -.01, 1.67, .61, -32,   0,  0, 1, 1,   -5,  1,  0),
    (2.52, -.02, 1.55, .66, -18,  -3, -3, 1, 1,  -17,  7,  9),  # Quick fizz recoil.
    (2.70, -.04, 1.47, .66,  -5,  -4, -5, 1, 1,   -8,  3,  6),
    (2.92, -.07, 1.43, .68,   1,  -3, -5, 1, 1,   19, -6, -4),
    (3.20, -.11, 1.42, .70,   5,   5, -2, 1, 1,   23,-11, -5),  # Inspect the can...
    (3.55, -.11, 1.42, .70,   5,  -3, -2, 1, 1,   22,  2,  7),  # ...from the other side.
    (3.85, -.11, 1.43, .70,   4,   5, -2, 1, 1,   24,-10, -6),
    (4.05, -.08, 1.47, .67,   0,   2, -1, 1, 1,   12, -4, -2),
    (4.35, -.02, 1.55, .62, -22,   0,  1, 1, 1,    6, -1,  0),
    (4.60, -.01, 1.66, .59, -36,   0,  0, 1, 1,    4,  0,  0),  # A careful sip.
    (4.95, -.01, 1.67, .59, -37,   0,  0, 1, 1,    3,  0,  0),
    (5.15, -.04, 1.50, .64, -14,   0,  0, 1, 1,   -6,  0,  0),
    (5.45, -.10, 1.40, .70,   2,   4, -2, 1, 1,  -14, -3,  3),  # "Ahh", the can at the chest.
    (5.85, -.11, 1.40, .70,   3,   6, -2, 1, 1,  -12, -4,  3),
    (6.10, -.13, 1.39, .716,   7,  10,  5, 1, .85, 12,-10, -4),
    (6.36, -.24, 1.28, .73,   5,  12,  9, 1, .35, 13, -9, -3),
    (6.60, -.34, 1.20, .69,   4,   9, 13, 1, 0,    7, -6, -2),
    (6.76, -.36, 1.18, .685,   4,   8, 13, 1, 0,    4, -3, -1),  # Stow at the flank.
    (6.92, -.35, 1.16, .62,   5,  10, 16, .3, 0,   1, -1,  0),
    (7.10, -.35, 1.16, .61,   5,  10, 16, 0, 0,    0,  0,  0),
)
RATE = 30  # glTF keys per second; LINEAR interpolation between them.


def sample_beats(beats=BEATS, rate=RATE):
    """Monotone cubic interpolation per control, baked to `rate` glTF keys per second."""
    times, *controls = zip(*beats)
    dt = [b - a for a, b in zip(times, times[1:])]
    tangents = []
    for values in controls:
        slopes = [(b - a) / h for a, b, h in zip(values, values[1:], dt)]
        derivatives = [0.0]
        for a, b, h, k in zip(slopes, slopes[1:], dt, dt[1:]):
            w1, w2 = 2*k + h, k + 2*h
            derivatives.append((w1 + w2) / (w1/a + w2/b) if a*b > 0 else 0.0)
        tangents.append(derivatives + [0.0])
    for i, h in enumerate(dt):
        steps = math.ceil(h * rate - 1e-9)
        for j in range(steps):
            u = j / steps
            yield (times[i] + u*h, *(
                (1-u)**2 * ((1+2*u)*v[i] + u*h*m[i])
                + u*u * ((3-2*u)*v[i+1] + (u-1)*h*m[i+1])
                for v, m in zip(controls, tangents)
            ))
    yield beats[-1]


def angles(pitch, yaw, roll):
    return (Quaternion((0, 1, 0), math.radians(yaw))
            @ Quaternion((0, 0, 1), math.radians(roll))
            @ Quaternion((1, 0, 0), math.radians(pitch)))


def quat_xyzw(q):
    return (q.x, q.y, q.z, q.w)


def transform(location, rotation):
    return Matrix.LocRotScale(location, rotation, None)


def grip_in_can(sign):
    # Down the length of the hand, the fingers wrap across the front of the
    # can instead of aiming into it. Mirroring X also reverses local thumb up.
    along = Vector((-sign*.30, -.25, .92)).normalized()
    thumb = Vector((0, sign*-1, 0))
    normal = thumb.cross(along).normalized()
    thumb = along.cross(normal)
    rotation = Matrix((thumb, along, normal)).transposed().to_quaternion()
    return transform(Vector((sign*.281, .018, -.174)), rotation)


def solve_elbow(shoulder, wrist, upper_length, lower_length, pole):
    direction = wrist - shoulder
    distance = min(direction.length, upper_length + lower_length - .0001)
    axis = direction.normalized()
    along = (distance**2 + upper_length**2 - lower_length**2) / (2 * distance)
    bend = (pole - axis * pole.dot(axis)).normalized()
    elbow = shoulder + axis*along + bend*math.sqrt(max(0.0, upper_length**2 - along**2))
    return elbow, shoulder + axis*distance


def animate(doc, idle, beats):
    ids = {node['name']: i for i, node in enumerate(doc['nodes'])}
    world = {}

    def idle_world(node):
        i = ids[node['name']]
        x, y, z, w = idle[i, 'rotation']
        local = Matrix.LocRotScale(Vector(idle[i, 'translation']), Quaternion((w, x, y, z)),
                                   Vector(idle[i, 'scale']))
        world[node['name']] = world[parent[node['name']]] @ local if node['name'] in parent else local
        for child in node.get('children', []):
            idle_world(doc['nodes'][child])

    parent = {doc['nodes'][i]['name']: node['name'] for node in doc['nodes'] for i in node.get('children', [])}
    idle_world(doc['nodes'][ids['root_motion']])
    spine = world['spine'].to_quaternion()
    head = world['head'].to_quaternion()
    animated = {(ids['head'], 'rotation'): []}
    for t, *v in beats:
        pitch, yaw, roll = v[-3:]
        q = spine.inverted() @ angles(pitch, yaw, roll) @ head
        key = (ids['head'], 'rotation')
        animated[key].append(quat_xyzw(q.normalized()) if any(v[-3:]) else idle[key])

    for sign, side, grasp_column in ((-1, 'R', 6), (1, 'L', 7)):
        names = [f'{joint}.{side}' for joint in ('collar', 'upper_arm', 'forearm', 'hand')]
        rotations = [world[name].to_quaternion() for name in names]
        anchor, start, joint, end = (world[name].translation for name in names)
        lengths = (joint - start).length, (end - joint).length
        grip = grip_in_can(sign)
        for t, *v in beats:
            strength = v[grasp_column]
            can = transform(Vector(v[:3]), angles(*v[3:6]))
            goal = can @ grip
            # Move the shoulder a little with the reach and solve the elbow
            # from the actual bone lengths. This leaves translation tracks and
            # the lower-body and all other clips untouched.
            wanted = end.lerp(goal.translation, strength)
            shoulder_follow = (end - anchor).rotation_difference(wanted - anchor)
            collar_turn = Quaternion().slerp(shoulder_follow, .66)
            offset = collar_turn @ (start - anchor)
            span = wanted - anchor
            if (span - offset).length > sum(lengths) - .012:
                reach_turn = offset.rotation_difference(span)
                reach = min(1.0, ((span - offset).length - sum(lengths) + .012) / .045)
                collar_turn = Quaternion().slerp(reach_turn, reach) @ collar_turn
            shoulder = anchor + collar_turn @ (start - anchor)
            idle_pole = joint - start
            pole = idle_pole.lerp(Vector((sign*.75, -.44, -.21)), strength*.70)
            elbow, wrist = solve_elbow(shoulder, wanted, *lengths, pole)
            if strength == 1 and (wrist - wanted).length > .001:
                raise ValueError(f'{side} grasp out of reach at {t:.3f} s')
            # Swing the idle bone axes toward the IK vectors without forcing
            # their twist to follow a moving elbow pole.
            upper_turn = (joint - start).rotation_difference(elbow - shoulder)
            lower_turn = (end - joint).rotation_difference(wrist - elbow)
            solved = [collar_turn @ rotations[0], upper_turn @ rotations[1],
                      lower_turn @ rotations[2], rotations[3].slerp(goal.to_quaternion(), strength)]
            previous = spine
            for name, q in zip(names, solved):
                key = (ids[name], 'rotation')
                local = (previous.inverted() @ q).normalized()
                keys = animated.setdefault(key, [])
                pose = Quaternion((idle[key][3], *idle[key][:3])) if strength == 0 else local
                if keys and sum(a*b for a, b in zip(quat_xyzw(pose), keys[-1])) < 0:
                    pose.negate()
                keys.append(quat_xyzw(pose))
                previous = q
    return animated, ids['hand.R']


CORAL = (.91, .118, .083, 1.)
RED_SHADOW = (.67, .060, .039, 1.)
SILVER = (.60, .66, .69, 1.)
SILVER_EDGE = (.82, .86, .88, 1.)
SILVER_DARK = (.40, .47, .51, 1.)


def make_can():
    # Separate vertices per face keep the twelve facets and the colored metal
    # bands crisp. The lid opening, raised loop, and rivet share this primitive.
    positions, normals, colors, indices = [], [], [], []

    def face(points, color):
        a, b, c = points[:3]
        normal = (b-a).cross(c-a).normalized()
        first = len(positions)
        positions.extend(points)
        normals.extend([normal] * len(points))
        colors.extend([color] * len(points))
        for i in range(1, len(points)-1):
            indices.extend((first, first+i, first+i+1))

    def ring(radius, y, *, rz=None, z=0., segments=12):
        rz = radius if rz is None else rz
        return [Vector((radius*math.cos(a), y, z + rz*math.sin(a)))
                for a in (math.tau*i/segments for i in range(segments))]

    def skin(low, high, color):
        for i in range(len(low)):
            j = (i + 1) % len(low)
            face([low[i], high[i], high[j], low[j]], color)

    def cap(boundary, center, color, top):
        for i in range(len(boundary)):
            a, b = boundary[i], boundary[(i + 1) % len(boundary)]
            face([center, b, a] if top else [center, a, b], color)

    shell = (
        (.128, -HEIGHT/2, SILVER_DARK), (.148, -.201, SILVER_EDGE),
        (.148, -.183, SILVER), (RADIUS, -.163, RED_SHADOW),
        (RADIUS, .140, CORAL), (.155, .171, CORAL), (.145, .186, RED_SHADOW),
        (.154, .190, SILVER), (.154, .207, SILVER_EDGE), (.144, HEIGHT/2, SILVER_EDGE),
        (.129, .199, SILVER_DARK),
    )
    rings = [ring(r, y) for r, y, _ in shell]
    for low, high, (_, _, color) in zip(rings, rings[1:], shell[1:]):
        skin(low, high, color)
    cap(rings[0], Vector((0, -HEIGHT/2, 0)), SILVER_DARK, top=False)
    cap(rings[-1], Vector((0, .199, 0)), SILVER, top=True)
    cap(ring(.049, .200, rz=.032, z=-.076, segments=8), Vector((0, .200, -.076)),
        (.11, .13, .15, 1.), top=True)
    outer = ring(.047, .216, rz=.062, z=.037, segments=8)
    hole = ring(.025, .216, rz=.038, z=.043, segments=8)
    skin(outer, hole, SILVER_EDGE)
    skin(ring(.047, .203, rz=.062, z=.037, segments=8), outer, SILVER_DARK)
    skin(hole, ring(.025, .203, rz=.038, z=.043, segments=8), SILVER_DARK)
    cap(ring(.016, .220, z=-.014, segments=8), Vector((0, .220, -.014)), SILVER, top=True)
    return positions, normals, colors, indices


def append_cola(source):
    shared = runpy.run_path(str(Path(__file__).with_name('add-naiwa-poke.py')))
    doc, original = shared['load_glb'](source)
    require, first_key = shared['require'], shared['first_key']
    animations = {a['name']: a for a in doc['animations']}
    require({'idle', 'poke', 'peek'} <= animations.keys() and 'cola' not in animations,
            'expected a Naiwa GLB with idle, poke, and peek, but no cola')
    require(all(m.get('name') != MATERIAL for m in doc['materials']), 'prop material already present')
    mesh, = (n for n in doc['nodes'] if 'mesh' in n and 'skin' in n)
    skin = doc['skins'][mesh['skin']]
    mesh = doc['meshes'][mesh['mesh']]
    blob = bytearray(original)

    def accessor(rows, kind, component=5126, *, target=None, bounds=False):
        offset = len(blob)
        fmt = '<' + {5121: 'B', 5123: 'H', 5126: 'f'}[component] * len(rows[0])
        for row in rows:
            blob.extend(struct.pack(fmt, *row))
        length = len(blob) - offset
        blob.extend(b'\x00' * (-length % 4))
        view = {'buffer': 0, 'byteOffset': offset, 'byteLength': length}
        if target is not None:
            view['target'] = target
        acc = {'bufferView': len(doc['bufferViews']), 'componentType': component,
               'count': len(rows), 'type': kind}
        if bounds:
            # Bounds must match the actual float32 representation in the GLB.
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
        require(key not in idle and first_key(doc, original, sampler['input']) == (0.0,)
                and sampler.get('interpolation', 'LINEAR') in {'LINEAR', 'STEP'}, 'unexpected idle layout')
        idle[key] = first_key(doc, original, sampler['output'])
        idle_tracks[key] = (target, sampler['output'])

    beats = list(sample_beats())
    animated, hand = animate(doc, idle, beats)
    require(animated.keys() <= idle_tracks.keys(), 'missing idle track for cola movement')
    fixed_time = accessor([(0.0,)], 'SCALAR', bounds=True)
    moving_time = accessor([(t,) for t, *_ in beats], 'SCALAR', bounds=True)
    clip = {'name': 'cola', 'channels': [], 'samplers': []}
    for key, (target, output) in idle_tracks.items():
        acc = doc['accessors'][output]
        if key in animated:
            output = accessor(animated[key], acc['type'])
            time = moving_time
        else:
            # View just idle's first key; don't duplicate existing samples.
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
    can_to_bind_mesh = inverse_bind.inverted() @ grip_in_can(-1).inverted()
    normal_to_bind_mesh = can_to_bind_mesh.to_3x3().inverted().transposed()
    positions, normals, colors, indices = make_can()
    attrs = {
        'POSITION': accessor([can_to_bind_mesh @ p for p in positions], 'VEC3', target=34962, bounds=True),
        'NORMAL': accessor([(normal_to_bind_mesh @ n).normalized() for n in normals], 'VEC3', target=34962),
        'COLOR_0': accessor(colors, 'VEC4', target=34962),
        'JOINTS_0': accessor([(joint, 0, 0, 0)]*len(positions), 'VEC4', 5121, target=34962),
        'WEIGHTS_0': accessor([(1., 0., 0., 0.)]*len(positions), 'VEC4', target=34962),
    }
    mesh['primitives'].append({'attributes': attrs, 'material': len(doc['materials']),
                               'indices': accessor([(i,) for i in indices], 'SCALAR', 5123, target=34963)})
    doc['materials'].append({'name': MATERIAL, 'pbrMetallicRoughness': {'metallicFactor': 0,
                                                                      'roughnessFactor': .58}})
    doc['buffers'][0]['byteLength'] = len(blob)
    output = shared['dump_glb'](doc, blob)
    require(len(output) <= 1_500_000, 'GLB exceeds 1.5 MB')
    return output


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('source', type=Path)
    parser.add_argument('output', type=Path)
    argv = sys.argv[sys.argv.index('--') + 1:] if '--' in sys.argv else sys.argv[1:]
    args = parser.parse_args(argv)
    args.output.write_bytes(append_cola(args.source.read_bytes()))


if __name__ == '__main__':
    main()
