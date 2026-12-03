#!/usr/bin/env python3
"""Append Naiwa's poke (default) or peek to a trusted GLB, without re-exporting.

Run with Blender or a Python interpreter that has bpy. For example, after
adding poke to a fresh export, append peek with:
    blender -b --factory-startup --python-exit-code 1 --python tools/add-naiwa-poke.py -- --clip peek source.glb output.glb
The source must not already contain the selected clip. Existing GLB data stays intact.
"""

import argparse
import json
import math
from pathlib import Path
import struct
import sys

import bpy  # Initializes mathutils when run with Blender's Python wheel.
from mathutils import Quaternion, Vector


def require(condition, message):
    if not condition:
        raise ValueError(message)


def load_glb(data):
    magic, version, total, size, kind = struct.unpack_from("<4sIII4s", data)
    require((magic, version, total, kind) == (b"glTF", 2, len(data), b"JSON"), "expected GLB 2.0")
    doc = json.loads(data[20:20 + size])
    length, kind = struct.unpack_from("<I4s", data, 20 + size)
    blob = data[28 + size:]
    require(
        kind == b"BIN\x00" and len(blob) == length and size % 4 == length % 4 == 0
        and len(doc["buffers"]) == 1 and "uri" not in doc["buffers"][0]
        and 0 <= length - doc["buffers"][0]["byteLength"] <= 3,
        "expected one embedded, aligned GLB buffer",
    )
    return doc, blob


def dump_glb(doc, blob):
    metadata = json.dumps(doc, ensure_ascii=False, separators=(",", ":"), allow_nan=False).encode()
    metadata += b" " * (-len(metadata) % 4)
    return (
        struct.pack("<4sIII4s", b"glTF", 2, 28 + len(metadata) + len(blob), len(metadata), b"JSON")
        + metadata + struct.pack("<I4s", len(blob), b"BIN\x00") + blob
    )


def first_key(doc, blob, index):
    acc = doc["accessors"][index]
    view = doc["bufferViews"][acc["bufferView"]]
    width = {"SCALAR": 1, "VEC3": 3, "VEC4": 4}[acc["type"]]
    offset = view.get("byteOffset", 0) + acc.get("byteOffset", 0)
    require(
        acc["componentType"] == 5126 and acc["count"] > 0 and "sparse" not in acc
        and view["buffer"] == 0 and all(offset + width * 4 <= end for end in (
            view.get("byteOffset", 0) + view["byteLength"], len(blob),
        )), "expected a dense float accessor",
    )
    value = struct.unpack_from("<" + "f" * width, blob, offset)
    require(all(map(math.isfinite, value)), "invalid idle key")
    return value


def angles(pitch, yaw, roll):
    return (Quaternion((0, 1, 0), math.radians(yaw))
            @ Quaternion((0, 0, 1), math.radians(roll))
            @ Quaternion((1, 0, 0), math.radians(pitch)))


# Seconds, recoil, guarding hand lift, and sideways glance strengths. Hold the
# guard briefly while the head catches up, then let both soften back to idle.
BEATS = (
    (.000, .00, .00, .00),
    (.050, .25, .14, .00),
    (.090, .78, .64, .03),
    (.135, 1.0, .98, .12),
    (.165, .93, 1.0, .39),
    (.235, .72, 1.0, .94),
    (.310, .62, 1.0, 1.0),
    (.465, .62, 1.0, 1.0),
    (.560, .49, .93, .81),
    (.670, .18, .46, .32),
    (.800, .00, .00, .00),
)


def movement(poses):
    def rot(name):
        x, y, z, w = poses[name, "rotation"]
        return Quaternion((w, x, y, z)).normalized()

    def rotated(name, angles_by_beat, parent=None):
        # Apply angles in the parent's idle chest frame, then express them in
        # the actual local frame of the GLB joint.
        parent = Quaternion() if parent is None else parent
        inverse = parent.inverted()
        base = rot(name)
        keys = []
        for a in angles_by_beat:
            q = (inverse @ angles(*a) @ parent @ base).normalized()
            keys.append((q.x, q.y, q.z, q.w) if any(a) else poses[name, "rotation"])
        return keys

    # Retract the chest away from the poke without touching hips or legs.
    # The head folds back down against that backward chest pitch.
    yield ("spine", "rotation"), rotated("spine", [(-13*r, 0, -4*r) for _, r, _, _ in BEATS], rot("hips"))
    parent = rot("hips")
    x, y, z = poses["spine", "translation"]
    down_back = parent.inverted() @ Vector((0, -.115, -.115))
    yield ("spine", "translation"), [
        (x + down_back.x*r, y + down_back.y*r, z + down_back.z*r) for _, r, _, _ in BEATS
    ]
    chest = parent @ rot("spine")
    yield ("head", "rotation"), rotated("head", [(25*r - 5*g, 25*g, -8*g) for _, r, _, g in BEATS], chest)
    for side, sign, strength in (("L", 1, 1.0), ("R", -1, .65)):
        upper, lower, hand = (f"{bone}.{side}" for bone in ("upper_arm", "forearm", "hand"))
        collar = rot(f"collar.{side}")
        upper_frame = collar @ rot(upper)
        lower_frame = upper_frame @ rot(lower)
        lift = [h * strength for _, _, h, _ in BEATS]
        yield (upper, "rotation"), rotated(upper, [(-12*h, -8*sign*h, -6*sign*h) for h in lift], collar)
        yield (lower, "rotation"), rotated(lower, [(-5*h, -6*sign*h, -17*sign*h) for h in lift], upper_frame)
        yield (hand, "rotation"), rotated(hand, [(4*h, 4*sign*h, 5*sign*h) for h in lift], lower_frame)


# Lead with the chest, let the head dip a fraction later, hold just long
# enough to read at small scale, and settle before turning onto the wall.
# Time, spine lean, relative head nod (both normalized to peak).
PEEK_BEATS = (
    (.000, .00, .00),
    (.045, .04, .00),
    (.100, .25, .08),
    (.170, .68, .32),
    (.235, .95, .72),
    (.310, 1.0, 1.0),
    (.440, .99, .98),
    (.545, .92, .94),
    (.630, .69, .78),
    (.715, .35, .43),
    (.800, .08, .10),
    (.880, .00, .00),
)


def peek_movement(poses):
    def rotation(name):
        x, y, z, w = poses[name, "rotation"]
        return Quaternion((w, x, y, z)).normalized()

    def pitch_keys(name, parent, degrees, cue):
        axis = parent.inverted() @ Vector((1, 0, 0))
        for beat in PEEK_BEATS:
            strength = beat[cue]
            if strength == 0:
                yield poses[name, "rotation"]
            else:
                q = (Quaternion(axis, math.radians(degrees * strength)) @ rotation(name)).normalized()
                yield (q.x, q.y, q.z, q.w)

    # GLB scene axes: +Y is up, +Z is forward. Rotate the upper body only;
    # hips, feet and root are held at the idle pose for the entire shot.
    hips = rotation("root_motion") @ rotation("hips")
    yield ("spine", "rotation"), list(pitch_keys("spine", hips, 22, 1))
    base = Vector(poses["spine", "translation"])
    forward_down = hips.inverted() @ Vector((0, -.105, .085))
    yield ("spine", "translation"), [tuple(base + forward_down * lean) for _, lean, _ in PEEK_BEATS]
    chest = hips @ rotation("spine")
    yield ("head", "rotation"), list(pitch_keys("head", chest, 16, 2))


def append_idle_clip(source, name, beats, animate):
    doc, original_blob = load_glb(source)
    names = {a["name"]: a for a in doc["animations"]}
    require("idle" in names and name not in names, f"expected Naiwa export with idle and no {name}")
    idle = names["idle"]
    blob = bytearray(original_blob)

    def accessor(values, kind):
        index = len(doc["accessors"])
        view = len(doc["bufferViews"])
        offset = len(blob)
        for row in values:
            blob.extend(struct.pack("<" + "f" * len(row), *row))
        doc["bufferViews"].append({"buffer": 0, "byteOffset": offset, "byteLength": len(blob) - offset})
        acc = {"bufferView": view, "componentType": 5126, "count": len(values), "type": kind}
        if kind == "SCALAR":
            acc["min"] = list(struct.unpack_from("<f", blob, offset))
            acc["max"] = list(struct.unpack_from("<f", blob, len(blob) - 4))
        doc["accessors"].append(acc)
        return index

    fixed_time = accessor([(0.0,)], "SCALAR")
    moving_time = accessor([(t,) for t, *_ in beats], "SCALAR")
    base, tracks = {}, {}
    for channel in idle["channels"]:
        target = channel["target"]
        key = (doc["nodes"][target["node"]]["name"], target["path"])
        sampler = idle["samplers"][channel["sampler"]]
        require(
            key not in base and sampler.get("interpolation", "LINEAR") in {"LINEAR", "STEP"}
            and first_key(doc, original_blob, sampler["input"]) == (0.0,),
            "unexpected idle track layout",
        )
        output = sampler["output"]
        base[key], tracks[key] = first_key(doc, original_blob, output), (target, output)
    adjusted = dict(animate(base))
    require(adjusted.keys() <= tracks.keys(), "missing idle track for authored movement")
    clip = {"name": name, "channels": [], "samplers": []}
    for key, (target, output) in tracks.items():
        acc = doc["accessors"][output]
        if key in adjusted:
            output = accessor(adjusted[key], acc["type"])
            time = moving_time
        else:
            # Hold unmodified transforms at idle's first key. Reuse a single
            # GLB buffer view, even when the idle channel has more keys.
            if acc["count"] != 1:
                output = len(doc["accessors"])
                doc["accessors"].append({
                    k: v for k, v in acc.items() if k not in {"min", "max"}
                } | {"count": 1})
            time = fixed_time
        clip["channels"].append({"sampler": len(clip["samplers"]), "target": target})
        clip["samplers"].append({"input": time, "output": output, "interpolation": "LINEAR"})
    doc["animations"].append(clip)
    doc["buffers"][0]["byteLength"] = len(blob)
    return dump_glb(doc, blob)


def add_poke(source):
    return append_idle_clip(source, "poke", BEATS, movement)


def add_peek(source):
    return append_idle_clip(source, "peek", PEEK_BEATS, peek_movement)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--clip", choices=("poke", "peek"), default="poke")
    parser.add_argument("source", type=Path)
    parser.add_argument("output", type=Path)
    argv = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else sys.argv[1:]
    args = parser.parse_args(argv)
    append = add_peek if args.clip == "peek" else add_poke
    args.output.write_bytes(append(args.source.read_bytes()))


if __name__ == "__main__":
    main()
