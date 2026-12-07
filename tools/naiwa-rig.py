#!/usr/bin/env python3
"""Pose helpers shared by Naiwa's M16 clips. Load it with runpy from a script that
runs under Blender or a Python interpreter with bpy (for mathutils):

    RIG = runpy.run_path(str(Path(__file__).with_name('naiwa-rig.py')))

It reads a base pose from an existing clip, solves arms and legs on the GLB's own
joints, and appends a clip (and optionally new joints and a skinned prop primitive)
after the existing buffer, leaving every earlier accessor and byte in place.
"""

import math
from pathlib import Path
import runpy
import struct

import bpy  # noqa: F401  Initializes mathutils in Blender's Python wheel.
from mathutils import Matrix, Quaternion, Vector


TOOLS = Path(__file__).resolve().parent
GLB = runpy.run_path(str(TOOLS / 'add-naiwa-poke.py'))
COLA = runpy.run_path(str(TOOLS / 'add-naiwa-cola.py'))
FAN = runpy.run_path(str(TOOLS / 'add-naiwa-fan.py'))
require = GLB['require']
angles, solve_elbow, quat_xyzw, transform = (
    COLA[name] for name in ('angles', 'solve_elbow', 'quat_xyzw', 'transform')
)
float_rows = FAN['float_rows']
MAX_JOINTS = 40
DEFAULTS = {'translation': (0., 0., 0.), 'rotation': (0., 0., 0., 1.), 'scale': (1., 1., 1.)}


def hermite(beats, rate=60):
    """Monotone cubic per control through the beats, sampled at least `rate` per second.
    Each beat is (seconds, *controls); controls hold still at the first and last beat."""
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
        steps = max(1, math.ceil(h * rate))
        for j in range(steps):
            u = j / steps
            yield (times[i] + u*h, *(
                (1-u)**2 * ((1+2*u)*v[i] + u*h*m[i]) + u*u * ((3-2*u)*v[i+1] + (u-1)*h*m[i+1])
                for v, m in zip(controls, tangents)
            ))
    yield tuple(beats[-1])


def quaternion(row):
    x, y, z, w = row
    return Quaternion((w, x, y, z)).normalized()


class Rig:
    """The GLB's nodes, a base pose read from one clip, and forward kinematics."""

    def __init__(self, doc, blob, clip, last=False):
        self.doc, self.blob = doc, blob
        self.nodes = doc['nodes']
        self.ids = {node.get('name'): i for i, node in enumerate(self.nodes)}
        self.parents = {child: i for i, node in enumerate(self.nodes) for child in node.get('children', [])}
        clips = {a['name']: a for a in doc['animations']}
        require(clip in clips, f'source has no {clip} clip')
        self.base, self.tracks = {}, {}
        for channel in clips[clip]['channels']:
            target = channel['target']
            key = target['node'], target['path']
            sampler = clips[clip]['samplers'][channel['sampler']]
            require(key not in self.base and key[1] in DEFAULTS
                    and sampler.get('interpolation', 'LINEAR') in {'LINEAR', 'STEP'},
                    f'unexpected {clip} track')
            kind, width = ('VEC4', 4) if key[1] == 'rotation' else ('VEC3', 3)
            rows = float_rows(doc, blob, sampler['output'], kind, width)
            self.base[key] = rows[-1] if last else rows[0]
            self.tracks[key] = target

    def index(self, name):
        return self.ids[name] if isinstance(name, str) else name

    def value(self, keys, node, path):
        node = self.index(node)
        key = node, path
        if key in keys:
            return keys[key]
        if key in self.base:
            return self.base[key]
        return tuple(self.nodes[node].get(path, DEFAULTS[path]))

    def local(self, keys, node):
        return Matrix.LocRotScale(Vector(self.value(keys, node, 'translation')),
                                  quaternion(self.value(keys, node, 'rotation')),
                                  Vector(self.value(keys, node, 'scale')))

    def world(self, keys, node):
        node = self.index(node)
        matrix = self.local(keys, node)
        while node in self.parents:
            node = self.parents[node]
            matrix = self.local(keys, node) @ matrix
        return matrix

    def set_rotation(self, keys, node, world_rotation):
        """Store a local rotation that gives `node` the world rotation asked for."""
        node = self.index(node)
        parent = self.world(keys, self.parents[node]).to_quaternion()
        keys[node, 'rotation'] = quat_xyzw((parent.inverted() @ world_rotation).normalized())

    def turn(self, keys, node, world_turn):
        """Rotate a joint by `world_turn` about its own position, in desktop axes."""
        node = self.index(node)
        self.set_rotation(keys, node, world_turn @ self.world(keys, node).to_quaternion())


def reach(rig, keys, side, goal, strength=1., pole=None, follow=.66, hand=None):
    """Move one arm so its hand joint meets `goal` (a world matrix), blended by
    `strength` from the arm in `keys`. The collar follows part of the way. `hand`
    overrides the hand's world rotation; by default it eases to the goal's."""
    if strength <= 0:
        return
    sign = 1 if side == 'L' else -1
    names = [f'{joint}.{side}' for joint in ('collar', 'upper_arm', 'forearm', 'hand')]
    frames = [rig.world(keys, name) for name in names]
    rotations = [m.to_quaternion() for m in frames]
    anchor, start, joint, end = (m.translation for m in frames)
    lengths = (joint - start).length, (end - joint).length
    wanted = end.lerp(goal.translation, strength)
    collar = Quaternion().slerp((end - anchor).rotation_difference(wanted - anchor), follow)
    offset, span = collar @ (start - anchor), wanted - anchor
    if (span - offset).length > sum(lengths) - .012:
        extra = min(1., ((span - offset).length - sum(lengths) + .012) / .045)
        collar = Quaternion().slerp(offset.rotation_difference(span), extra) @ collar
    shoulder = anchor + collar @ (start - anchor)
    bend = pole if pole is not None else Vector((sign*.75, -.44, -.21))
    elbow, wrist = solve_elbow(shoulder, wanted, *lengths, (joint - start).lerp(bend, strength*.70))
    require(strength < 1 or (wrist - wanted).length <= .002, f'{side} hand out of reach')
    upper = (joint - start).rotation_difference(elbow - shoulder) @ rotations[1]
    lower = (end - joint).rotation_difference(wrist - elbow) @ rotations[2]
    if hand is None:
        hand = rotations[3].slerp(goal.to_quaternion(), strength)
    for name, rotation in zip(names, (collar @ rotations[0], upper, lower, hand)):
        rig.set_rotation(keys, name, rotation)


def plant(rig, keys, side, ankle, foot):
    """Solve thigh and shin so the ankle lands on `ankle` with the foot's world rotation
    `foot`. The knee bends in the plane it already bends in, so an unmoved leg keeps
    exactly its pose."""
    names = [f'{joint}.{side}' for joint in ('thigh', 'shin', 'foot')]
    frames = [rig.world(keys, name) for name in names]
    rotations = [m.to_quaternion() for m in frames]
    start, joint, end = (m.translation for m in frames)
    lengths = (joint - start).length, (end - joint).length
    require((ankle - start).length < sum(lengths) - .002, f'{side} leg cannot reach its foot')
    knee, reached = solve_elbow(start, ankle, *lengths, joint - start)
    require((reached - ankle).length <= .001, f'{side} leg solve missed its foot')
    thigh = (joint - start).rotation_difference(knee - start) @ rotations[0]
    shin = (end - joint).rotation_difference(ankle - knee) @ rotations[1]
    for name, rotation in zip(names, (thigh, shin, foot)):
        rig.set_rotation(keys, name, rotation)


def skin_points(doc, blob, rig, keys, joints, positions, weights, inverse_binds):
    """Skinned world points for one pose, for the scripts' own contact checks."""
    palette = {}
    out = []
    for position, joint4, weight4 in zip(positions, joints, weights):
        point = Vector()
        for joint, weight in zip(joint4, weight4):
            if weight:
                if joint not in palette:
                    node = doc['skins'][0]['joints'][joint]
                    palette[joint] = rig.world(keys, node) @ inverse_binds[joint]
                point += weight * (palette[joint] @ Vector(position))
        out.append(point)
    return out


def body_mesh(doc, blob):
    """Positions, joints and weights of the non-prop primitives, plus inverse binds."""
    model, = (n for n in doc['nodes'] if 'mesh' in n and 'skin' in n)
    skin = doc['skins'][model['skin']]
    binds = float_rows(doc, blob, skin['inverseBindMatrices'], 'MAT4', 16)
    inverse_binds = [Matrix([row[i:i + 4] for i in range(0, 16, 4)]).transposed() for row in binds]
    positions, joints, weights = [], [], []
    for primitive in doc['meshes'][model['mesh']]['primitives']:
        material = doc['materials'][primitive['material']].get('name', '')
        if material.startswith('prop:'):
            continue
        attrs = primitive['attributes']
        positions += float_rows(doc, blob, attrs['POSITION'], 'VEC3', 3)
        weights += float_rows(doc, blob, attrs['WEIGHTS_0'], 'VEC4', 4)
        joints += read_joints(doc, blob, attrs['JOINTS_0'])
    return positions, joints, weights, inverse_binds


def read_joints(doc, blob, index):
    acc = doc['accessors'][index]
    view = doc['bufferViews'][acc['bufferView']]
    fmt = {5121: 'B', 5123: 'H'}[acc['componentType']]
    size = struct.calcsize('<' + fmt)
    stride = view.get('byteStride', 4 * size)
    start = view.get('byteOffset', 0) + acc.get('byteOffset', 0)
    return [struct.unpack_from('<4' + fmt, blob, start + i*stride) for i in range(acc['count'])]


class Writer:
    """Appends accessors, joints, a clip and prop primitives after the original buffer."""

    def __init__(self, doc, original):
        self.doc = doc
        self.blob = bytearray(original)
        model, = (n for n in doc['nodes'] if 'mesh' in n and 'skin' in n)
        self.skin = doc['skins'][model['skin']]
        self.mesh = doc['meshes'][model['mesh']]

    def accessor(self, rows, kind, component=5126, *, target=None, bounds=False):
        blob, doc = self.blob, self.doc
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
            columns = list(zip(*struct.iter_unpack(fmt, blob[offset:offset + length])))
            acc.update(min=list(map(min, columns)), max=list(map(max, columns)))
        doc['bufferViews'].append(view)
        doc['accessors'].append(acc)
        return len(doc['accessors']) - 1

    def add_joint(self, name, parent, local):
        """A new skin joint under `parent` with rest transform `local`. Returns (node, joint index,
        bind matrix): mesh points given in the joint's own frame map to bind space by the matrix."""
        doc, skin = self.doc, self.skin
        require(all(n.get('name') != name for n in doc['nodes']), f'{name} already exists')
        require(len(skin['joints']) < MAX_JOINTS, f'skin would exceed {MAX_JOINTS} joints')
        binds = float_rows(doc, bytes(self.blob), skin['inverseBindMatrices'], 'MAT4', 16)
        parent_node = self.index(parent)
        parent_ibm = Matrix([binds[skin['joints'].index(parent_node)][i:i + 4]
                             for i in range(0, 16, 4)]).transposed()
        bind = parent_ibm.inverted() @ local
        binds.append(tuple(x for column in bind.inverted().transposed() for x in column))
        node = len(doc['nodes'])
        doc['nodes'].append({'name': name, 'translation': tuple(local.translation),
                             'rotation': quat_xyzw(local.to_quaternion())})
        doc['nodes'][parent_node].setdefault('children', []).append(node)
        skin['joints'].append(node)
        skin['inverseBindMatrices'] = self.accessor(binds, 'MAT4')
        return node, len(skin['joints']) - 1, bind

    def index(self, name):
        return next(i for i, n in enumerate(self.doc['nodes']) if n.get('name') == name)

    def joint(self, name):
        return self.skin['joints'].index(self.index(name))

    def bind(self, name):
        binds = float_rows(self.doc, bytes(self.blob), self.skin['inverseBindMatrices'], 'MAT4', 16)
        return Matrix([binds[self.joint(name)][i:i + 4] for i in range(0, 16, 4)]).transposed().inverted()

    def clip(self, name, rig, beats, keyframes, extra=()):
        """`keyframes` maps (node, path) to one row per beat; other base tracks hold their
        base value. `extra` adds (node, path, rows) channels for new joints."""
        doc = self.doc
        require(all(a['name'] != name for a in doc['animations']), f'{name} already exists')
        fixed = self.accessor([(0.,)], 'SCALAR', bounds=True)
        moving = self.accessor([(b[0],) for b in beats], 'SCALAR', bounds=True)
        clip = {'name': name, 'channels': [], 'samplers': []}

        def channel(target, rows, time):
            kind = 'VEC4' if target['path'] == 'rotation' else 'VEC3'
            clip['channels'].append({'sampler': len(clip['samplers']), 'target': target})
            clip['samplers'].append({'input': time, 'output': self.accessor(rows, kind),
                                     'interpolation': 'LINEAR'})

        require(keyframes.keys() <= rig.tracks.keys(), 'keyframes outside the base tracks')
        for key, target in rig.tracks.items():
            if key in keyframes:
                channel(target, keyframes[key], moving)
            else:
                channel(target, [rig.base[key]], fixed)
        for node, path, rows in extra:
            channel({'node': node, 'path': path}, rows, moving)
        doc['animations'].append(clip)

    def primitive(self, material, positions, normals, colors, joints, indices, roughness=.7):
        doc = self.doc
        require(all(m.get('name') != material for m in doc['materials']), f'{material} already exists')
        attrs = {
            'POSITION': self.accessor(positions, 'VEC3', target=34962, bounds=True),
            'NORMAL': self.accessor(normals, 'VEC3', target=34962),
            'COLOR_0': self.accessor(colors, 'VEC4', target=34962),
            'JOINTS_0': self.accessor([(j, 0, 0, 0) for j in joints], 'VEC4', 5121, target=34962),
            'WEIGHTS_0': self.accessor([(1., 0., 0., 0.)] * len(positions), 'VEC4', target=34962),
        }
        self.mesh['primitives'].append({
            'attributes': attrs, 'material': len(doc['materials']),
            'indices': self.accessor([(i,) for i in indices], 'SCALAR', 5123, target=34963),
        })
        doc['materials'].append({'name': material, 'pbrMetallicRoughness': {
            'metallicFactor': 0., 'roughnessFactor': roughness}})

    def finish(self):
        self.doc['buffers'][0]['byteLength'] = len(self.blob)
        output = GLB['dump_glb'](self.doc, self.blob)
        require(len(output) <= 1_500_000, 'GLB exceeds 1.5 MB')
        return output


class Mesh:
    """Flat-shaded faces with a color and a joint each, in a prop's own frame."""

    def __init__(self):
        self.positions, self.normals, self.colors, self.joints, self.indices = [], [], [], [], []

    def face(self, points, color, joint=0):
        points = [Vector(p) for p in points]
        a, b, c = points[:3]
        normal = (b - a).cross(c - a)
        if normal.length < 1e-12:
            return
        normal.normalize()
        first = len(self.positions)
        self.positions += points
        self.normals += [normal] * len(points)
        self.colors += [color] * len(points)
        self.joints += [joint] * len(points)
        for i in range(1, len(points) - 1):
            self.indices += (first, first + i, first + i + 1)

    def lathe(self, profile, color, joint=0, segments=12, colors=None, axis=None):
        """Revolve (radius, height) points about local +Y, outward normals; `axis` maps to
        another frame. `colors` may give one color per profile band."""
        rings = [[Vector((r*math.cos(a), y, r*math.sin(a)))
                  for a in (math.tau*i/segments for i in range(segments))] for r, y in profile]
        if axis is not None:
            rings = [[axis @ p for p in ring] for ring in rings]
        for band, (low, high) in enumerate(zip(rings, rings[1:])):
            shade = colors[band] if colors else color
            for i in range(segments):
                j = (i + 1) % segments
                self.face((low[i], high[i], high[j], low[j]), shade, joint)
        return rings

    def cap(self, ring, color, joint=0, up=True):
        center = sum(ring, Vector()) / len(ring)
        for i in range(len(ring)):
            a, b = ring[i], ring[(i + 1) % len(ring)]
            self.face((center, b, a) if up else (center, a, b), color, joint)

    def mapped(self, matrix):
        normal = matrix.to_3x3().inverted().transposed()
        return ([matrix @ p for p in self.positions],
                [(normal @ n).normalized() for n in self.normals])
