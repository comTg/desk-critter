#!/usr/bin/env python3
"""Retiming pass after appending all M15/M16 clips to Naiwa's trusted GLB.

Run with Blender, as with the other Naiwa asset tools:
    blender -b --factory-startup --python-exit-code 1 --python tools/retime-naiwa-shows.py -- source.glb output.glb
Only animation timestamps change. Match the prop visibility endpoints in pet.toml
by adding each clip's extra time to its stow time; the reveal times are unchanged.
"""

import argparse
from pathlib import Path
import runpy
import struct
import sys


# Original clip length, then (start, end, extra seconds) for each beat to stretch.
# Keep the brisk fizz recoil, fishing yank and window bracing entry at their original pace.
TIMING = {
    'cola': (3.10, ((.77, 1.29, .75), (1.64, 2.21, 1.05))),  # Sip, then look at the can.
    'magnifier': (2.80, ((.64, 2.06, 1.70),)),               # Sweep and nod.
    'umbrella': (3.72, ((.90, 2.52, 1.70),)),                # Open canopy and test for rain.
    'fan': (2.80, ((.52, 1.97, 1.70),)),                     # Open and fan twice.
    'handkerchief': (3.60, ((.94, 2.68, 1.70),)),             # Wipe and fold.
    'ride': (1.40, ((.50, .92, .80),)),                      # Keep the braced silhouette longer.
    'stretch': (2.30, ((.78, 1.52, 1.20),)),                 # Linger at the top.
    'hesitate': (.80, ((.33, .72, .14),)),                   # Keep the jump cue under one second.
    'fishing': (3.40, ((1.84, 2.52, 1.90),)),                # Let the boot swing in view.
    'cups': (3.46, ((1.54, 2.40, 1.65),)),                   # Belly catch and innocent look.
}


def retime(source):
    glb = runpy.run_path(str(Path(__file__).with_name('add-naiwa-poke.py')))
    require = glb['require']
    doc, original = glb['load_glb'](source)
    blob = bytearray(original)
    animations = doc['animations']
    accessors = doc['accessors']
    for name, (length, beats) in TIMING.items():
        clip = next(a for a in animations if a['name'] == name)
        samplers = clip['samplers']
        varying = {s['input'] for s in samplers if accessors[s['input']]['count'] > 1}
        require(len(varying) == 1, f'{name}: expected one varying time track')
        index, = varying
        require(all(s.get('interpolation', 'LINEAR') == 'LINEAR' for s in samplers),
                f'{name}: expected linear samples')
        require(not any(s['input'] == index for a in animations if a is not clip for s in a['samplers']),
                f'{name}: time track is shared by another clip')
        accessor = accessors[index]
        view_index = accessor['bufferView']
        view = doc['bufferViews'][view_index]
        count = accessor['count']
        offset = view.get('byteOffset', 0)
        require(accessor['type'] == 'SCALAR' and accessor['componentType'] == 5126
                and not accessor.get('byteOffset') and 'sparse' not in accessor
                and view['buffer'] == 0 and 'byteStride' not in view and view['byteLength'] == 4 * count
                and sum(a.get('bufferView') == view_index for a in accessors) == 1,
                f'{name}: expected a dedicated packed float time track')
        fmt = f'<{count}f'
        times = struct.unpack_from(fmt, original, offset)
        require(times[0] == 0 and abs(times[-1] - length) < 1e-5,
                f'{name}: unexpected original duration (already retimed?)')
        adjusted = []
        for time in times:
            delay = 0.0
            for start, end, extra in beats:
                u = min(1.0, max(0.0, (time - start) / (end - start)))
                # Ease in and out of the stretch; keep the original speed outside it.
                delay += extra * u * u * (3.0 - 2.0 * u)
            adjusted.append(time + delay)
        struct.pack_into(fmt, blob, offset, *adjusted)
        written = struct.unpack_from(fmt, blob, offset)
        require(all(a < b for a, b in zip(written, written[1:])), f'{name}: unordered keys')
        accessor['max'] = [written[-1]]
    return glb['dump_glb'](doc, bytes(blob))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('source', type=Path)
    parser.add_argument('output', type=Path)
    args = parser.parse_args(sys.argv[sys.argv.index('--') + 1:] if '--' in sys.argv else None)
    if args.source.resolve() == args.output.resolve():
        parser.error('source and output must be different files')
    args.output.write_bytes(retime(args.source.read_bytes()))


if __name__ == '__main__':
    main()
