#!/usr/bin/env python3
"""Generate the embedded M4 test asset without an editor or third-party modules."""

import argparse
import json
import math
from pathlib import Path
import struct
import sys

ASSET = Path(__file__).resolve().parents[1] / "assets/pets/placeholder/model.glb"
JOINTS = (0.24, 0.58, 0.92)
RADIUS = 0.24
HEIGHT = 1.40
SEGMENTS = 24


class Glb:
    def __init__(self):
        self.binary = bytearray()
        self.views = []
        self.accessors = []

    def accessor(self, layout, dimensions, values, *, target=None, **bounds):
        self.binary.extend(b"\0" * (-len(self.binary) % 4))
        offset = len(self.binary)
        pack = struct.Struct("<" + layout).pack
        for value in values:
            self.binary.extend(pack(*value))
        view = len(self.views)
        buffer_view = {
            "buffer": 0, "byteOffset": offset, "byteLength": len(self.binary) - offset,
        }
        if target is not None:
            buffer_view["target"] = target
        self.views.append(buffer_view)
        index = len(self.accessors)
        self.accessors.append({
            "bufferView": view,
            "componentType": {"f": 5126, "H": 5123, "B": 5121}[layout[-1]],
            "count": len(values), "type": dimensions, **bounds,
        })
        return index

    def build(self, scene):
        self.binary.extend(b"\0" * (-len(self.binary) % 4))
        scene.update(
            asset={"version": "2.0", "generator": "desk-critter generate-placeholder.py"},
            buffers=[{"byteLength": len(self.binary)}],
            bufferViews=self.views, accessors=self.accessors,
        )
        manifest = json.dumps(scene, separators=(",", ":")).encode()
        manifest += b" " * (-len(manifest) % 4)
        chunks = (
            struct.pack("<I4s", len(manifest), b"JSON") + manifest
            + struct.pack("<I4s", len(self.binary), b"BIN\0") + self.binary
        )
        return struct.pack("<4sII", b"glTF", 2, 12 + len(chunks)) + chunks


def smoothstep(low, high, value):
    x = max(0, min(1, (value - low) / (high - low)))
    return x * x * (3 - 2 * x)


def capsule(glb):
    cap_steps, body_steps = 6, 30
    profile = []
    for i in range(cap_steps + 1):
        angle = -math.pi / 2 + i * math.pi / (2 * cap_steps)
        profile.append((RADIUS * (1 + math.sin(angle)), math.cos(angle), math.sin(angle)))
    for i in range(1, body_steps + 1):
        y = RADIUS + i * (HEIGHT - 2 * RADIUS) / body_steps
        profile.append((y, 1, 0))
    for i in range(1, cap_steps + 1):
        angle = i * math.pi / (2 * cap_steps)
        profile.append((HEIGHT - RADIUS * (1 - math.sin(angle)), math.cos(angle), math.sin(angle)))

    positions, normals, colors, joints, weights, indices = [], [], [], [], [], []
    for row, (y, radial, vertical) in enumerate(profile):
        lower = smoothstep(0.40, 0.76, y)
        upper = smoothstep(0.77, 1.08, y)
        weight = (1 - lower, lower - upper, upper, 0)
        joint = tuple(i if influence else 0 for i, influence in enumerate(weight))
        for column in range(SEGMENTS):
            angle = math.tau * column / SEGMENTS
            x, z = radial * math.cos(angle), radial * math.sin(angle)
            positions.append((RADIUS * x, y, RADIUS * z))
            normals.append((x, vertical, z))
            # Two pale bands and one front stripe make deformation and depth easy to see.
            stripe = smoothstep(0.43, 0.87, math.sin(angle))
            band = max(1 - smoothstep(0.035, 0.07, abs(y - joint)) for joint in JOINTS[1:])
            tint = 0.51 * stripe + 0.28 * band
            dark, light = (0.037, 0.29, 0.31), (0.38, 0.77, 0.56)
            colors.append(tuple(a + (b - a) * tint for a, b in zip(dark, light)))
            joints.append(joint)
            weights.append(weight)
            if row:
                next_column = (column + 1) % SEGMENTS
                a, b = (row - 1) * SEGMENTS + column, row * SEGMENTS + column
                c, d = row * SEGMENTS + next_column, (row - 1) * SEGMENTS + next_column
                if row > 1:
                    indices.extend([(a,), (c,), (d,)])
                if row < len(profile) - 1:
                    indices.extend([(a,), (b,), (c,)])

    position_bounds = {
        "min": [min(axis) for axis in zip(*positions)],
        "max": [max(axis) for axis in zip(*positions)],
    }
    array_buffer, element_array_buffer = 34962, 34963
    return {
        "attributes": {
            "POSITION": glb.accessor("3f", "VEC3", positions, target=array_buffer, **position_bounds),
            "NORMAL": glb.accessor("3f", "VEC3", normals, target=array_buffer),
            "COLOR_0": glb.accessor("3f", "VEC3", colors, target=array_buffer),
            "JOINTS_0": glb.accessor("4B", "VEC4", joints, target=array_buffer),
            "WEIGHTS_0": glb.accessor("4f", "VEC4", weights, target=array_buffer),
        },
        "indices": glb.accessor("H", "SCALAR", indices, target=element_array_buffer),
    }


def rotation(z_degrees, x_degrees):
    z, x = (math.radians(degrees) / 2 for degrees in (z_degrees, x_degrees))
    return (
        math.sin(x) * math.cos(z), math.sin(x) * math.sin(z),
        math.cos(x) * math.sin(z), math.cos(x) * math.cos(z),
    )


def clips(glb):
    # t, root offset (x, y), then each joint's Z and X rotation in degrees.
    poses = {
        "idle": [
            (0, (0, 0), (0, 0), (-8, 0), (10, 0)),
            (0.8, (0, 0.02), (2, 2), (7, 0), (-6, -5)),
            (1.6, (0, 0), (0, 0), (-8, 0), (10, 0)),
        ],
        "walk": [
            (0, (0, 0), (0, 0), (-16, 5), (12, 0)),
            (0.22, (0.05, 0.045), (-7, 0), (15, -6), (17, 8)),
            (0.44, (0, 0), (3, 0), (15, 5), (-12, 0)),
            (0.66, (-0.05, 0.045), (8, 0), (-16, -6), (-17, -8)),
            (0.88, (0, 0), (0, 0), (-16, 5), (12, 0)),
        ],
        "climb": [
            (0, (0, 0), (-15, 0), (-28, -10), (39, 0)),
            (0.30, (0.09, 0.10), (-21, 0), (-12, 10), (22, -8)),
            (0.60, (0, 0), (-15, 0), (-28, -10), (39, 0)),
        ],
        "fall": [
            (0, (0, 0.08), (0, -8), (18, 8), (-28, 4)),
            (0.30, (0, 0.06), (8, 12), (-22, -10), (26, -8)),
            (0.60, (0, 0.08), (0, -8), (18, 8), (-28, 4)),
        ],
        "land": [
            (0, (0, 0.05), (0, -8), (18, 8), (-28, 4)),
            (0.18, (0, -0.025), (12, -12), (35, 20), (-57, -12)),
            (0.39, (0, 0.01), (-5, 4), (-15, -10), (19, 4)),
            (0.62, (0, 0), (0, 0), (-8, 0), (10, 0)),
        ],
        "dangle": [
            (0, (0, 0), (-16, 0), (22, 6), (-17, 0)),
            (0.52, (0, 0), (16, 0), (-22, -6), (17, 0)),
            (1.04, (0, 0), (-16, 0), (22, 6), (-17, 0)),
        ],
        "sit": [
            (0, (0, -0.025), (-10, 0), (-40, 9), (52, -8)),
            (0.75, (0, -0.025), (-8, 0), (-35, 7), (45, 1)),
            (1.50, (0, -0.025), (-10, 0), (-40, 9), (52, -8)),
        ],
    }
    for name, frames in poses.items():
        times = glb.accessor(
            "f", "SCALAR", [(pose[0],) for pose in frames], min=[0], max=[frames[-1][0]],
        )
        channels, samplers = [], []
        keys = [(pose[1][0], JOINTS[0] + pose[1][1], 0) for pose in frames]
        tracks = [(1, "translation", keys)]
        for joint in range(3):
            keys = [rotation(*pose[joint + 2]) for pose in frames]
            tracks.append((joint + 1, "rotation", keys))
        for node, path, keys in tracks:
            width = len(keys[0])
            tangent = (0,) * width
            values = [value for key in keys for value in (tangent, key, tangent)]
            output = glb.accessor(f"{width}f", f"VEC{width}", values)
            channels.append({"sampler": len(samplers), "target": {"node": node, "path": path}})
            samplers.append({"input": times, "output": output, "interpolation": "CUBICSPLINE"})
        yield {"name": name, "channels": channels, "samplers": samplers}


def generate():
    glb = Glb()
    mesh = capsule(glb)
    inverse_bind = glb.accessor(
        "16f", "MAT4",
        [(1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, -y, 0, 1) for y in JOINTS],
    )
    animations = list(clips(glb))
    return glb.build({
        "scene": 0,
        "scenes": [{"nodes": [0, 1]}],
        "nodes": [
            {"name": "Bending capsule", "mesh": 0, "skin": 0},
            {"name": "Base", "translation": [0, JOINTS[0], 0], "children": [2]},
            {"name": "Middle", "translation": [0, JOINTS[1] - JOINTS[0], 0], "children": [3]},
            {"name": "Tip", "translation": [0, JOINTS[2] - JOINTS[1], 0]},
        ],
        "meshes": [{"primitives": [mesh]}],
        "skins": [{"joints": [1, 2, 3], "skeleton": 1, "inverseBindMatrices": inverse_bind}],
        "animations": animations,
    })


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="verify the checked-in GLB bytes")
    arguments = parser.parse_args()
    generated = generate()
    if arguments.check:
        if not ASSET.exists() or ASSET.read_bytes() != generated:
            sys.exit(f"{ASSET} differs from its generator")
    else:
        ASSET.write_bytes(generated)
