#!/usr/bin/env python3
"""Regenerate Naiwa's M15-M18 show clips in place on the shipped GLB.

    blender -b --factory-startup --python-exit-code 1 --python tools/rework-naiwa-shows.py -- source.glb output.glb

tools/build-naiwa.py starts from art files that are not in the repository, so the
add-naiwa-*.py chain cannot be replayed from scratch. This script keeps the mesh, skin,
joints, props and every other clip of the given GLB, and rebuilds each show clip from the
current tables in its add-naiwa-*.py script, at the clip's old index. The umbrella is
rebuilt before the rain, which borrows its right arm and canopy. Unmoved tracks share
one-key accessors, and buffer data that nothing references any more is dropped.
The output is checked against the source: every other clip, the mesh, skin and nodes
must decode to the same bytes.
"""

import argparse
from pathlib import Path
import runpy
import sys


TOOLS = Path(__file__).resolve().parent
RIG = runpy.run_path(str(TOOLS / 'naiwa-rig.py'))
GLB = RIG['GLB']
require, hermite, Rig, Writer = RIG['require'], RIG['hermite'], RIG['Rig'], RIG['Writer']

PROPS = ('cola', 'magnifier', 'umbrella', 'fan', 'handkerchief')
REACTIONS = ('ride', 'stretch', 'hesitate')
SCENES = ('rain', 'door-enter', 'door-exit')
SHOWS = (*PROPS, *REACTIONS, 'fishing', 'cups', *SCENES)
WIDTH = {'SCALAR': 1, 'VEC2': 2, 'VEC3': 3, 'VEC4': 4, 'MAT4': 16}
SIZE = {5120: 1, 5121: 1, 5122: 2, 5123: 2, 5125: 4, 5126: 4}


def script(name):
    return runpy.run_path(str(TOOLS / f'add-naiwa-{name}.py'))


class SharedWriter(Writer):
    """Writer that stores each distinct one-key accessor (an unmoved track's value, or a
    still track's single time) only once across all the clips it writes."""

    def __init__(self, doc, blob):
        super().__init__(doc, blob)
        self.single = {}

    def accessor(self, rows, kind, component=5126, *, target=None, bounds=False):
        if len(rows) != 1 or target is not None:
            return super().accessor(rows, kind, component, target=target, bounds=bounds)
        key = kind, component, bounds, tuple(rows[0])
        if key not in self.single:
            self.single[key] = super().accessor(rows, kind, component, bounds=bounds)
        return self.single[key]


def node(doc, name):
    index, = (i for i, n in enumerate(doc['nodes']) if n.get('name') == name)
    return index


def pose(rig):
    """The rig's base pose for every node and path. The M15 scripts ran before the prop
    joints existed and walk the whole tree, so those joints need their rest values too."""
    return {(i, path): rig.value({}, i, path)
            for i in range(len(rig.nodes)) for path in ('translation', 'rotation', 'scale')}


def prop_clip(name, doc, blob):
    module = script(name)
    beats = list(module['sample_beats']())
    if name == 'fan':
        rig = Rig(doc, blob, 'sit', last=True)
        tracks, _ = module['animate'](doc, pose(rig), beats, module['grip_in_fan']())
        folded = module['FOLDED']
        extra = [(node(doc, module['HINGE']), 'scale',
                  [(folded + (1 - folded) * b[8], 1., 1.) for b in beats])]
        return rig, beats, tracks, extra
    rig = Rig(doc, blob, 'idle')
    tracks, _ = module['animate'](doc, pose(rig), beats)
    extra = []
    if name == 'umbrella':
        extra.append((node(doc, module['CANOPY']), 'scale',
                      [module['canopy_scale'](b[8]) for b in beats]))
    elif name == 'handkerchief':
        _, orientation, _ = module['GRIP'].inverted().decompose()
        turn, xyz_w = module['fold_turn'], module['xyz_w']
        extra.append((node(doc, module['HINGE']), 'rotation',
                      [xyz_w((orientation @ turn(b[7])).normalized()) for b in beats]))
    return rig, beats, tracks, extra


def reaction_clip(name, doc, blob):
    module = script('reactions')
    body = module['Body'](doc, blob)
    beats, tracks = module['CLIPS'][name](body)
    return body.rig, beats, tracks, ()


def fishing_clip(doc, blob):
    module = script('fishing')
    rig = Rig(doc, blob, 'idle')
    beats = list(hermite(module['BEATS'], module['RATE']))
    nodes = tuple(node(doc, f'fishing.{part}') for part in ('rod', 'line', 'boot'))
    return (rig, beats, *module['animate'](rig, beats, nodes))


def cups_clip(doc, blob):
    module = script('cups')
    rig = Rig(doc, blob, 'sit', last=True)
    beats = list(hermite(module['BEATS'], module['RATE']))
    return (rig, beats, *module['animate'](doc, blob, rig, beats, node(doc, 'cups.top')))


def compact(doc, blob):
    """Drop accessors and buffer views that nothing references; pack what is left in order."""
    used = set()
    for mesh in doc['meshes']:
        for primitive in mesh['primitives']:
            used |= set(primitive['attributes'].values())
            used |= {primitive['indices']} if 'indices' in primitive else set()
            for target in primitive.get('targets', ()):
                used |= set(target.values())
    used |= {skin['inverseBindMatrices'] for skin in doc.get('skins', ()) if 'inverseBindMatrices' in skin}
    for clip in doc['animations']:
        used |= {i for sampler in clip['samplers'] for i in (sampler['input'], sampler['output'])}
    require(not any('sparse' in acc for acc in doc['accessors']) and not doc.get('images'),
            'unexpected sparse accessors or images')
    accessors = sorted(used)
    views = sorted({doc['accessors'][i]['bufferView'] for i in accessors})
    packed, view_index, new_views = bytearray(), {}, []
    for old in views:
        view = dict(doc['bufferViews'][old])
        require(view['buffer'] == 0, 'expected one buffer')
        packed.extend(b'\0' * (-len(packed) % 4))
        start = view.get('byteOffset', 0)
        view['byteOffset'] = len(packed)
        packed.extend(blob[start:start + view['byteLength']])
        view_index[old] = len(new_views)
        new_views.append(view)
    packed.extend(b'\0' * (-len(packed) % 4))
    accessor_index = {old: new for new, old in enumerate(accessors)}
    doc['accessors'] = [dict(doc['accessors'][old], bufferView=view_index[doc['accessors'][old]['bufferView']])
                        for old in accessors]
    doc['bufferViews'] = new_views
    for mesh in doc['meshes']:
        for primitive in mesh['primitives']:
            primitive['attributes'] = {k: accessor_index[v] for k, v in primitive['attributes'].items()}
            if 'indices' in primitive:
                primitive['indices'] = accessor_index[primitive['indices']]
            for target in primitive.get('targets', ()):
                target.update({k: accessor_index[v] for k, v in target.items()})
    for skin in doc.get('skins', ()):
        if 'inverseBindMatrices' in skin:
            skin['inverseBindMatrices'] = accessor_index[skin['inverseBindMatrices']]
    for clip in doc['animations']:
        for sampler in clip['samplers']:
            sampler['input'] = accessor_index[sampler['input']]
            sampler['output'] = accessor_index[sampler['output']]
    doc['buffers'][0]['byteLength'] = len(packed)
    return bytes(packed)


def elements(doc, blob, index):
    """An accessor's elements as raw bytes, independent of where they sit in the buffer."""
    acc = doc['accessors'][index]
    view = doc['bufferViews'][acc['bufferView']]
    size = SIZE[acc['componentType']] * WIDTH[acc['type']]
    stride = view.get('byteStride', size)
    start = view.get('byteOffset', 0) + acc.get('byteOffset', 0)
    return (acc['type'], acc['componentType'],
            b''.join(blob[start + i*stride:start + i*stride + size] for i in range(acc['count'])))


def check_kept(before, after, rebuilt=SHOWS):
    """Everything but the rebuilt clips must decode exactly as it did."""
    (old, old_blob), (new, new_blob) = before, after
    require(old['nodes'] == new['nodes'] and old['materials'] == new['materials'],
            'nodes or materials changed')
    for a, b in zip(old['skins'], new['skins'], strict=True):
        require(elements(old, old_blob, a['inverseBindMatrices'])
                == elements(new, new_blob, b['inverseBindMatrices']) and a['joints'] == b['joints'],
                'skin changed')
    for mesh_a, mesh_b in zip(old['meshes'], new['meshes'], strict=True):
        for a, b in zip(mesh_a['primitives'], mesh_b['primitives'], strict=True):
            require(a['attributes'].keys() == b['attributes'].keys() and a.get('material') == b.get('material'),
                    'primitive layout changed')
            for key in a['attributes']:
                require(elements(old, old_blob, a['attributes'][key])
                        == elements(new, new_blob, b['attributes'][key]), f'mesh {key} changed')
            require(elements(old, old_blob, a['indices']) == elements(new, new_blob, b['indices']),
                    'mesh indices changed')
    require([c['name'] for c in old['animations']] == [c['name'] for c in new['animations']],
            'clip order changed')
    for a, b in zip(old['animations'], new['animations']):
        if a['name'] in rebuilt:
            continue
        require([c['target'] for c in a['channels']] == [c['target'] for c in b['channels']],
                f'{a["name"]} channels changed')
        for sa, sb in zip(a['samplers'], b['samplers'], strict=True):
            require(sa.get('interpolation') == sb.get('interpolation')
                    and elements(old, old_blob, sa['input']) == elements(new, new_blob, sb['input'])
                    and elements(old, old_blob, sa['output']) == elements(new, new_blob, sb['output']),
                    f'{a["name"]} keys changed')


def clip_bytes(doc, clip, counted):
    """Bytes of the accessors this clip references that no earlier clip did."""
    total = 0
    for sampler in clip['samplers']:
        for index in (sampler['input'], sampler['output']):
            if index not in counted:
                counted.add(index)
                total += doc['bufferViews'][doc['accessors'][index]['bufferView']]['byteLength']
    return total


def rework(source):
    doc, original = GLB['load_glb'](source)
    before = GLB['load_glb'](source)
    names = [clip['name'] for clip in doc['animations']]
    require(set(SHOWS) <= set(names) and len(names) == len(set(names)), 'expected each show clip once')
    doc['animations'] = [clip for clip in doc['animations'] if clip['name'] not in SHOWS]
    writer = SharedWriter(doc, original)
    for name in SHOWS:
        if name in SCENES:
            break
        blob = bytes(writer.blob)
        if name in PROPS:
            rig, beats, tracks, extra = prop_clip(name, doc, blob)
        elif name in REACTIONS:
            rig, beats, tracks, extra = reaction_clip(name, doc, blob)
        elif name == 'fishing':
            rig, beats, tracks, extra = fishing_clip(doc, blob)
        else:
            rig, beats, tracks, extra = cups_clip(doc, blob)
        writer.clip(name, rig, beats, tracks, extra)
    # The rain samples the new umbrella clip, so build the scenes from the writer's buffer.
    blob = bytes(writer.blob)
    rig = Rig(doc, blob, 'idle')
    for name, beats, keys, extra in list(script('scenes')['clips'](doc, blob)):
        writer.clip(name, rig, beats, keys, extra)
    clips = {clip['name']: clip for clip in doc['animations']}
    doc['animations'] = [clips[name] for name in names]
    packed = compact(doc, writer.blob)
    check_kept(before, (doc, packed))
    output = GLB['dump_glb'](doc, packed)
    require(len(output) <= 1_500_000, f'GLB exceeds 1.5 MB ({len(output)} bytes)')
    counted = set()
    for clip in doc['animations']:
        size = clip_bytes(doc, clip, counted)
        if clip['name'] in SHOWS:
            times = [doc['accessors'][s['input']] for s in clip['samplers']]
            print(f"{clip['name']:13s} {max(t['max'][0] for t in times):5.2f} s "
                  f"{max(t['count'] for t in times):4d} keys {size:7d} bytes")
    print(f'GLB {len(source)} -> {len(output)} bytes')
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
