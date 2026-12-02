"""Build Naiwa from the front, left and back turnaround in Blender 4.5.

Run with blender -b --factory-startup --python-exit-code 1 --python tools/build-naiwa.py
    -- --out /path/to/naiwa [--previews]
"""
import argparse
import heapq
import math
from pathlib import Path
import sys

import bmesh
import bpy
from mathutils import Euler, Matrix, Quaternion, Vector
from mathutils.bvhtree import BVHTree


FPS = 24
HEIGHT = 2.2
WALK_FRAMES = 24
STANCE_FRAMES = 14
CLIMB_FRAMES = 20
CLIMB_TRAVEL = .36
CLIMB_TOP_FRAMES = 24
# Front half-width and left-view depth profile, in Blender units. Front is -Y.
PROFILE = [
    (0.505, 0.04, -0.035, 0.065),
    (0.535, 0.23, -0.24, 0.25),
    (0.60, 0.36, -0.38, 0.40),
    (0.70, 0.45, -0.51, 0.49),
    (0.87, 0.52, -0.59, 0.55),
    (1.01, 0.54, -0.61, 0.565),
    (1.18, 0.525, -0.575, 0.55),
    (1.35, 0.47, -0.49, 0.50),
    (1.52, 0.39, -0.375, 0.425),
    (1.66, 0.32, -0.29, 0.355),
    (1.77, 0.277, -0.275, 0.305),
    (1.84, 0.258, -0.32, 0.264),
    (1.895, 0.25, -0.395, 0.235),
    (1.925, 0.252, -0.425, 0.22),
    (1.955, 0.257, -0.409, 0.20),
    (2.025, 0.250, -0.377, 0.165),
    (2.10, 0.210, -0.323, 0.105),
    (2.16, 0.150, -0.26, 0.03),
    (2.194, 0.072, -0.193, -0.053),
    (HEIGHT, 0.001, -0.124, -0.122),
]
GOLD = (0.98, 0.767, 0.255)
CREAM = (0.966, 0.803, 0.53)
OLIVE = (0.39, 0.32, 0.145)
HIPS = (0.0, 0.02, 0.63)
SPINE = (0.0, 0.01, 0.91)
NECK = (0.0, -0.02, 1.52)
COLLAR = (0.222, -0.013, 1.52)
SHOULDER = (0.326, -0.032, 1.50)
ELBOW = (0.610, -0.145, 1.255)
WRIST = (0.678, -0.286, 1.015)
PALM = (0.708, -0.327, 0.933)
HIP = (0.251, 0.045, 0.660)
KNEE = (0.27, -0.016, 0.386)
ANKLE = (0.298, 0.037, 0.137)
TOE = (0.298, -0.229, 0.068)
ACTIONS = (
    ("idle", 80, True), ("walk", WALK_FRAMES, True), ("climb", CLIMB_FRAMES, True),
    ("climb-top", CLIMB_TOP_FRAMES, False),
    ("fall", 24, True), ("land", 10, False), ("dangle", 28, True),
    ("sit", 20, False), ("lie", 42, False), ("think", 30, False),
)


def smooth(a, b, value):
    t = min(1.0, max(0.0, (value - a) / (b - a)))
    return t * t * (3.0 - 2.0 * t)


def lerp(a, b, t):
    return a + (b - a) * t


def mix(a, b, t):
    return tuple(lerp(x, y, t) for x, y in zip(a, b))


def side(point, sign):
    return Vector((sign * point[0], point[1], point[2]))


def profile_at(z):
    for low, high in zip(PROFILE, PROFILE[1:]):
        if z <= high[0]:
            t = max(0, (z - low[0]) / (high[0] - low[0]))
            return mix(low[1:], high[1:], t)
    return PROFILE[-1][1:]


def mesh_object(name, vertices, faces):
    mesh = bpy.data.meshes.new(name)
    mesh.from_pydata(vertices, [], faces)
    mesh.update()
    obj = bpy.data.objects.new(name, mesh)
    bpy.context.collection.objects.link(obj)
    return obj


def rings(name, rows):
    count = len(rows[0])
    vertices = [point for row in rows for point in row]
    faces = [tuple(reversed(range(count)))]
    for start in range(0, len(vertices) - count, count):
        for i in range(count):
            a, b = start + i, start + (i + 1) % count
            faces.append((a, b, b + count, a + count))
    faces.append(tuple(range(len(vertices) - count, len(vertices))))
    obj = mesh_object(name, vertices, faces)
    edit = bmesh.new()
    edit.from_mesh(obj.data)
    bmesh.ops.recalc_face_normals(edit, faces=edit.faces)
    edit.to_mesh(obj.data)
    edit.free()
    return obj


def ellipsoid(name, center, scales):
    bpy.ops.mesh.primitive_uv_sphere_add(segments=24, ring_count=16, location=center)
    obj = bpy.context.object
    obj.name = name
    for vertex in obj.data.vertices:
        vertex.co = tuple(v * scale for v, scale in zip(vertex.co, scales))
    return obj


def tube(name, stations, sign, count=20):
    centers = [side(center, sign) for center, _ in stations]
    rows = []
    for i, (center, (_, radii)) in enumerate(zip(centers, stations)):
        axis = (centers[min(i + 1, len(centers) - 1)] - centers[max(0, i - 1)]).normalized()
        width = axis.cross(Vector((0, 1, 0))).normalized()
        depth = width.cross(axis)
        rows.append([
            center + radii[0] * width * math.cos(angle) + radii[1] * depth * math.sin(angle)
            for angle in (math.tau * j / count for j in range(count))
        ])
    obj = rings(name, rows)
    subdivide(obj, 2)
    return obj


def select(*objects):
    bpy.ops.object.select_all(action="DESELECT")
    for obj in objects:
        obj.select_set(True)
    bpy.context.view_layer.objects.active = objects[0]


def subdivide(obj, levels):
    select(obj)
    modifier = obj.modifiers.new("Smooth source surface", "SUBSURF")
    modifier.levels = levels
    bpy.ops.object.modifier_apply(modifier=modifier.name)


def make_body():
    rows = []
    for z, width, front, back in PROFILE:
        rows.append([
            (width * math.cos(angle),
             (front + back) / 2 + (back - front) / 2 * math.sin(angle), z)
            for angle in (math.tau * j / 48 for j in range(48))
        ])
    trunk = rings("Pear-shaped body", rows)
    subdivide(trunk, 2)
    parts = [trunk]
    for sign in (-1, 1):
        parts.append(tube("Arm", [
            ((0.208, -0.012, 1.577), (0.11, 0.142)),
            (SHOULDER, (0.133, 0.156)),
            ((0.460, -0.069, 1.410), (0.128, 0.143)),
            (ELBOW, (0.122, 0.119)),
            ((0.652, -0.217, 1.136), (0.108, 0.103)),
            (WRIST, (0.076, 0.071)),
            (PALM, (0.094, 0.060)),
            ((0.716, -0.337, 0.901), (0.069, 0.044)),
        ], sign))
        digits = [
            ((.653, -.319, .962), (.618, -.354, .947), (.594, -.350, .912), .031),
            ((.657, -.339, .927), (.642, -.361, .875), (.637, -.388, .829), .030),
            ((.711, -.337, .920), (.712, -.358, .862), (.714, -.382, .809), .032),
            ((.756, -.319, .924), (.771, -.338, .872), (.772, -.341, .829), .029),
        ]
        for start, middle, tip, radius in digits:
            parts.append(tube("Finger", [
                (start, (radius, radius)), (middle, (radius, radius)),
                (tip, (radius * .88, radius * .88)),
            ], sign, 12))
            parts.append(ellipsoid("Finger pad", side(tip, sign), (radius * .88,) * 3))
        parts.append(tube("Tapered leg", [
            ((0.218, 0.063, 0.821), (0.169, 0.218)),
            ((0.246, 0.046, 0.603), (0.179, 0.206)),
            (KNEE, (0.129, 0.146)),
            ((0.292, 0.028, 0.196), (0.079, 0.087)),
            (ANKLE, (0.066, 0.072)),
            ((0.300, 0.018, 0.067), (0.070, 0.080)),
        ], sign))
        parts.append(ellipsoid("Heel", side((0.304, -0.032, 0.068), sign),
                               (0.137, 0.163, 0.087)))
        for x, y, width, length, splay in [(.227, -.16, .061, .162, -.16),
                                           (.306, -.174, .063, .189, .03),
                                           (.394, -.130, .059, .153, .22)]:
            toe = ellipsoid("Webbed toe", side((x, y, .062), sign), (width, length, .071))
            toe.rotation_euler.z = sign * splay
            parts.append(toe)
    for part in parts:
        if part.name.startswith(("Heel", "Webbed toe")):
            for vertex in part.data.vertices:
                vertex.co.z = max(0.001 - part.location.z, vertex.co.z)

    select(*parts)
    bpy.ops.object.join()
    # Union the overlapping high-resolution surfaces into a continuous skin.
    trunk.name = "Naiwa skin"
    trunk.data.remesh_voxel_size = 0.010
    bpy.ops.object.voxel_remesh()
    source_vertices = len(trunk.data.vertices)
    polish = trunk.modifiers.new("Smooth the fused shoulder and hip", "SMOOTH")
    polish.factor = 0.7
    polish.iterations = 5
    bpy.ops.object.modifier_apply(modifier=polish.name)
    trunk.data.calc_loop_triangles()
    decimate = trunk.modifiers.new("Retopologized triangle budget", "DECIMATE")
    decimate.ratio = min(1.0, 7200 / len(trunk.data.loop_triangles))
    bpy.ops.object.modifier_apply(modifier=decimate.name)
    refine_belly_color_boundary(trunk.data)
    min_z = min(v.co.z for v in trunk.data.vertices)
    for vertex in trunk.data.vertices:
        if vertex.co.z < min_z + 0.006:
            vertex.co.z = 0.0
    print(f"Fused source vertices: {source_vertices}; retopologized vertices: {len(trunk.data.vertices)}", flush=True)
    return trunk


def belly_oval(point):
    width, front, back = profile_at(point.z)
    # Measure around the belly so the flank stays visible in profile.
    longitude = math.atan2(point.x / width, (front + back - 2 * point.y) / (back - front))
    oval = math.hypot(longitude / 1.24, (point.z - 1.10) / 0.46)
    radius = math.hypot(point.x / width, (2 * point.y - front - back) / (back - front))
    return max(oval, 1 + 4 * (radius - 1.065))


def refine_belly_color_boundary(mesh):
    # Cut the two edges of the painted oval into the shared skin. A gradual
    # transition across that narrow strip stays smooth on the animated flank.
    edit = bmesh.new()
    edit.from_mesh(mesh)
    bmesh.ops.triangulate(edit, faces=list(edit.faces))
    for level in (.985, 1.014):
        values = {v: belly_oval(v.co) for v in edit.verts}
        crossings = {}
        for face in edit.faces:
            edges = [edge for edge in face.edges
                     if (values[edge.verts[0]] < level) != (values[edge.verts[1]] < level)]
            if len(edges) == 2:
                crossings[face] = edges
        cuts = {}
        for edge in dict.fromkeys(e for edges in crossings.values() for e in edges):
            a, b = edge.verts
            lo, hi = 0., 1.
            for _ in range(12):
                t = (lo + hi) * .5
                if (belly_oval(a.co.lerp(b.co, t)) < level) == (values[a] < level):
                    lo = t
                else:
                    hi = t
            _, cuts[edge] = bmesh.utils.edge_split(edge, a, (lo + hi) * .5)
        for face, (a, b) in crossings.items():
            bmesh.utils.face_split(face, cuts[a], cuts[b])
        bmesh.ops.triangulate(edit, faces=list(edit.faces))
    edit.to_mesh(mesh)
    edit.free()


def make_eye(sign):
    x, z = .165, 2.045
    width, front, back = profile_at(z)
    y = (front + back) / 2 - (back - front) / 2 * math.sqrt(1 - (x / width) ** 2)
    normal = side((.66, -.75, .17), sign).normalized()
    center = side((x, y, z), sign) - .020 * normal
    across = Vector((0, 0, 1)).cross(normal).normalized()
    up = normal.cross(across)
    angles = (0.012, .13, .26, .39, .48, .54, .59, .64, .73, .87, 1.04,
              1.23, 1.43, 1.58, 1.78, 2.03, 2.32, 2.65, 3.13)
    rows = [
        [center + normal * (0.052 * math.cos(phi))
         + math.sin(phi) * (0.069 * math.cos(theta) * across + 0.075 * math.sin(theta) * up)
         for theta in (math.tau * j / 24 for j in range(24))]
        for phi in angles
    ]
    obj = rings("Independent eye", rows)
    for vertex in obj.data.vertices:
        phi = angles[vertex.index // 24]
        iris = mix((.60, .71, .39), (.41, .52, .26), smooth(.69, 1.5, phi))
        color = mix((0.035, 0.035, 0.023), iris, smooth(.54, .64, phi))
        theta = math.tau * (vertex.index % 24) / 24
        u, v = math.sin(phi) * math.cos(theta), math.sin(phi) * math.sin(theta)
        glint = .60 * smooth(.22, .06, math.hypot(u + .18, v - .25))
        set_color(obj, vertex.index, mix(color, (.90, .94, .77), glint))
    return obj


def make_mouth():
    vertices = []
    for i in range(29):
        t = i / 14 - 1
        x, z = t * 0.112, 1.923 + 0.004 * t * t
        for dz in (-0.007, 0.007):
            height = z + dz * max(0.14, 1 - t * t)
            width, front, back = profile_at(height)
            y = (front + back) * 0.5 - (back - front) * 0.5 * math.sqrt(1 - (x / width) ** 2)
            vertices.append((x, y - 0.005, height))
    obj = mesh_object("Tapered mouth line", vertices,
                      [(i, i + 2, i + 3, i + 1) for i in range(0, len(vertices) - 2, 2)])
    for vertex in obj.data.vertices:
        strength = smooth(1.0, 0.65, abs((vertex.index // 2) / 14 - 1))
        set_color(obj, vertex.index, mix((0.70, 0.42, 0.12), (0.18, 0.083, 0.028), strength))
    return obj


def set_color(obj, index, color):
    attribute = obj.data.color_attributes.get("Clay")
    if attribute is None:
        attribute = obj.data.color_attributes.new(name="Clay", type="BYTE_COLOR", domain="POINT")
        obj.data.color_attributes.active_color = attribute
    attribute.data[index].color_srgb = (*color, 1.0)


def material():
    clay = bpy.data.materials.new("Matte clay vertex color")
    clay.use_nodes = True
    nodes = clay.node_tree.nodes
    color = nodes.new("ShaderNodeVertexColor")
    color.layer_name = "Clay"
    shader = nodes.get("Principled BSDF")
    shader.inputs["Base Color"].default_value = (1.0, 1.0, 1.0, 1.0)
    shader.inputs["Roughness"].default_value = 0.79
    shader.inputs["Specular IOR Level"].default_value = 0.28
    clay.node_tree.links.new(color.outputs["Color"], shader.inputs["Base Color"])
    return clay


def surface_distances(neighbors, seeds):
    distances = [math.inf] * len(neighbors)
    queue = [(0.0, vertex) for vertex in seeds]
    heapq.heapify(queue)
    for vertex in seeds:
        distances[vertex] = 0.0
    while queue:
        distance, vertex = heapq.heappop(queue)
        if distance != distances[vertex]:
            continue
        for neighbor, length in neighbors[vertex]:
            candidate = distance + length
            if candidate < distances[neighbor]:
                distances[neighbor] = candidate
                heapq.heappush(queue, (candidate, neighbor))
    return distances


def arm_weights(mesh, neighbors):
    arm_vertices, torso_vertices = [], []
    path = [(.81, .71, -.38), (PALM[2], PALM[0], PALM[1]),
            (WRIST[2], WRIST[0], WRIST[1]), (ELBOW[2], ELBOW[0], ELBOW[1]),
            (SHOULDER[2], SHOULDER[0], SHOULDER[1]), (1.69, .23, -.015)]
    for vertex in mesh.vertices:
        x, y, z = vertex.co
        x = abs(x)
        if x < .29 or z < .70 or z > 1.67:
            torso_vertices.append(vertex.index)
            continue
        width, front, back = profile_at(z)
        torso_radius = math.hypot(x / width, (2 * y - front - back) / (back - front))
        # Interpolate the centerline by height. The fingers and palm sit further
        # forward than the elbow even where their frontal silhouettes overlap.
        for (z0, x0, y0), (z1, x1, y1) in zip(path, path[1:]):
            if z <= z1:
                t = max(0., (z - z0) / (z1 - z0))
                break
        arm_radius = math.hypot((x - lerp(x0, x1, t)) / .16, (y - lerp(y0, y1, t)) / .16)
        if x > .39 and z < 1.62 and torso_radius > 1.075 and arm_radius < 1.35:
            arm_vertices.append(vertex.index)
        elif torso_radius < .995 or arm_radius > 1.70:
            torso_vertices.append(vertex.index)

    # Measure distance along the connected skin so weights cannot jump across
    # the small air gap between the belly and the underside of the upper arm.
    from_arm = surface_distances(neighbors, arm_vertices)
    from_torso = surface_distances(neighbors, torso_vertices)
    weights = []
    for arm, torso in zip(from_arm, from_torso):
        if not math.isfinite(arm):
            weights.append(0.0)
        elif not math.isfinite(torso):
            weights.append(1.0)
        else:
            weights.append(smooth(-0.175, 0.175, torso - arm))
    return weights


def crease_shade(body):
    # Bake only short-range occlusion into the clay, especially between the toe
    # pads and under the chin. Distant limbs can move away after binding.
    mesh = body.data
    surface = BVHTree.FromPolygons([v.co for v in mesh.vertices],
                                   [tuple(p.vertices) for p in mesh.polygons])
    shade = []
    for vertex in mesh.vertices:
        normal = vertex.normal.normalized()
        tangent = normal.orthogonal().normalized()
        across = normal.cross(tangent)
        origin = vertex.co + normal * .003
        occlusion = 0.
        for i in range(10):
            angle = math.tau * i / 10
            direction = .55 * normal + .835 * (math.cos(angle) * tangent + math.sin(angle) * across)
            _, _, _, distance = surface.ray_cast(origin, direction, .15)
            if distance is not None:
                occlusion += 1 - distance / .15
        shade.append(1 - .28 * occlusion / 10)
    return shade


def rig_character():
    body = make_body()
    for v, shade in zip(body.data.vertices, crease_shade(body)):
        x, _, z = v.co
        belly = smooth(1.014, .985, belly_oval(v.co))
        gloves = smooth(1.035, .904, z) * smooth(.53, .61, abs(x))
        toes = smooth(0.20, 0.035, z)
        skin = mix((.87, .60, .175), GOLD, smooth(.14, 1.76, z))
        pigment = mix(skin, CREAM, belly)
        color = mix(pigment, OLIVE, max(gloves, toes))
        set_color(body, v.index, tuple(shade * channel for channel in color))
    eyes = [make_eye(sign) for sign in (-1, 1)]
    mouth = make_mouth()
    clay = material()
    for obj in [body, *eyes, mouth]:
        obj.data.materials.append(clay)
        for polygon in obj.data.polygons:
            polygon.use_smooth = True

    armature = bpy.data.armatures.new("Naiwa skeleton")
    rig = bpy.data.objects.new("Naiwa rig", armature)
    bpy.context.collection.objects.link(rig)
    rig.show_in_front = True
    select(rig)
    bpy.ops.object.mode_set(mode="EDIT")

    def bone(name, head, tail, parent=None, connected=False):
        item = armature.edit_bones.new(name)
        item.head, item.tail = head, tail
        if parent:
            item.parent = armature.edit_bones[parent]
            item.use_connect = connected

    bone("root_motion", (0, 0, 0), (0, 1, 0))
    bone("hips", HIPS, SPINE, "root_motion")
    bone("spine", SPINE, NECK, "hips", True)
    bone("head", NECK, (0, -.12, 2.14), "spine", True)
    for sign, lr in [(-1, "R"), (1, "L")]:
        for a, b, start, end, connected in [
            ("collar", "spine", COLLAR, SHOULDER, False),
            ("upper_arm", "collar", SHOULDER, ELBOW, True),
            ("forearm", "upper_arm", ELBOW, WRIST, True),
            ("hand", "forearm", WRIST, PALM, True),
            ("thigh", "hips", HIP, KNEE, False),
            ("shin", "thigh", KNEE, ANKLE, True),
            ("foot", "shin", ANKLE, TOE, True),
        ]:
            parent = b if b in {"spine", "hips"} else f"{b}.{lr}"
            bone(f"{a}.{lr}", side(start, sign), side(end, sign), parent, connected)
    bpy.ops.object.mode_set(mode="OBJECT")

    for obj in [body, *eyes, mouth]:
        groups = {item.name: obj.vertex_groups.new(name=item.name) for item in armature.bones}
        if obj != body:
            groups["head"].add(list(range(len(obj.data.vertices))), 1, "REPLACE")
            continue
        neighbors = [[] for _ in obj.data.vertices]
        for edge in obj.data.edges:
            a, b = edge.vertices
            length = (obj.data.vertices[a].co - obj.data.vertices[b].co).length
            neighbors[a].append((b, length))
            neighbors[b].append((a, length))
        arm_blends = arm_weights(obj.data, neighbors)
        arm_direction = (Vector(WRIST) - Vector(SHOULDER)).normalized()
        shoulder_direction = (Vector(ELBOW) - Vector(SHOULDER)).normalized()
        shoulder, elbow, wrist = map(Vector, (SHOULDER, ELBOW, WRIST))
        weights_by_vertex = []
        for v in obj.data.vertices:
            x, y, z = v.co
            lr = "L" if x >= 0 else "R"
            x = abs(x)
            arm = arm_blends[v.index]
            # The underside of the belly overhangs both thighs. Confine their
            # influence to the hip socket instead of pulling the apron with a knee.
            hip_radius = math.hypot(x - HIP[0], .92 * (y - HIP[1]))
            leg = smooth(.78, .50, z) * lerp(1.0, smooth(.35, .12, hip_radius), smooth(.43, .55, z))
            leg *= smooth(.045, .13, x) * (1 - arm)
            spine = smooth(0.68, 1.09, z)
            head = smooth(1.47, 1.77, z)
            arm_point = Vector((x, y, z))
            forearm = smooth(-0.092, 0.086, (arm_point - elbow).dot(arm_direction))
            hand = smooth(-0.055, 0.058, (arm_point - wrist).dot(arm_direction))
            collar = 0.78 * smooth(0.163, 0.014, (arm_point - shoulder).dot(shoulder_direction))
            shin = smooth(0.485, 0.294, z)
            foot = smooth(0.206, 0.113, z)
            weights = {
                "hips": (1 - arm - leg) * (1 - spine),
                "spine": (1 - arm - leg) * spine * (1 - head),
                "head": (1 - arm - leg) * spine * head,
                f"collar.{lr}": arm * (1 - forearm) * collar,
                f"upper_arm.{lr}": arm * (1 - forearm) * (1 - collar),
                f"forearm.{lr}": arm * forearm * (1 - hand),
                f"hand.{lr}": arm * forearm * hand,
                f"thigh.{lr}": leg * (1 - shin),
                f"shin.{lr}": leg * shin * (1 - foot),
                f"foot.{lr}": leg * shin * foot,
            }
            weights_by_vertex.append(tuple(weights.get(name, 0.0) for name in groups))

        # Smooth neighboring weights over the fused shoulder and hip seams.
        for _ in range(4):
            weights_by_vertex = [
                tuple(lerp(value, sum(column) / len(adjacent), 0.43)
                      for value, column in zip(own, zip(*(weights_by_vertex[n] for n, _ in adjacent))))
                if adjacent else own
                for own, adjacent in zip(weights_by_vertex, neighbors)
            ]
        for vertex, weights in enumerate(weights_by_vertex):
            top = sorted(zip(groups, weights), key=lambda item: -item[1])[:4]
            total = sum(weight for _, weight in top)
            for name, weight in top:
                if weight > 0:
                    groups[name].add([vertex], weight / total, "REPLACE")
    select(body, *eyes, mouth)
    bpy.ops.object.join()
    body.name = "Naiwa"
    body.parent = rig
    modifier = body.modifiers.new("Naiwa skin deformation", "ARMATURE")
    modifier.object = rig
    return rig, body


def solve_joint(base, target, first_length, second_length, pole):
    direction = (target - base).normalized()
    distance = min((target - base).length, first_length + second_length - .0001)
    distance = max(distance, abs(first_length - second_length) + .0001)
    middle = (distance ** 2 + first_length ** 2 - second_length ** 2) / (2 * distance)
    bend = (pole - direction * pole.dot(direction)).normalized()
    return base + middle * direction + math.sqrt(max(0, first_length ** 2 - middle ** 2)) * bend, base + distance * direction


def climb_contact(phase):
    """Move down at the climbing speed while planted, then reset off the wall."""
    if phase < .5:
        return CLIMB_TRAVEL * (1 - 2 * phase), 0
    swing = 2 * phase - 1
    return CLIMB_TRAVEL * smooth(0, 1, swing), math.sin(math.pi * swing) ** 2


def configure_pose(rig, action, phase):
    crossing_top = action == "climb-top"
    climbing = action in {"climb", "climb-top"}
    prone = action == "lie"
    stride_phase = 0.0 if crossing_top or prone or action == "think" else phase
    stand = smooth(.30, .93, phase) if crossing_top else 0.0
    # Separate the loaded squat, hand plant, weight transfer, and release of
    # the rear feet. Reversing the clip uses the same planted hands to push up.
    crouch = smooth(0, .23, phase) if prone else 0.0
    plant = smooth(.17, .50, phase) if prone else 0.0
    transfer = smooth(.57, .81, phase) if prone else 0.0
    release = smooth(.81, .98, phase) if prone else 0.0
    lower = smooth(0, 1, phase) if action == "sit" else 0.0
    t = math.tau * stride_phase
    wave = math.sin(t)
    inhale = 0.5 - 0.5 * math.cos(t)
    root = Vector((0, 0, 0))
    hips_angles = (0., 0., 0.)
    chest_angles = (0.0, 0.014 * wave, 0.016 * wave)
    head_angles = (0.006 * inhale, -0.025 * wave, -0.021 * wave)
    if action in {"idle", "think"} or prone:
        look = smooth(.12, 1, phase) if action == "think" else 0.0
        root = Vector((.013 + .006 * wave, .008, -.019))
        hips_angles = (.012, -.016, .014)
        chest_angles = (-.021 * inhale - .07 * look, .009 * wave, -.015)
        head_angles = (-.018 + .024 * inhale - .24 * look,
                       .011 * wave - .19 * look, .047 * wave + .28 * look)
        if prone:
            root *= 1 - crouch
            hips_angles = mix(hips_angles, (0, 0, 0), crouch)
            chest_angles = mix(chest_angles, (.04, 0, 0), plant)
            head_angles = mix(head_angles, (-.22, 0, 0), plant)
            head_angles = mix(head_angles, (-.58, 0, 0), transfer)
            head_angles = mix(head_angles, (-.65, 0, 0), release)
    elif action == "walk":
        passing = .5 - .5 * math.cos(2 * t - .45)
        root = Vector((.037 * wave, -.004, -.066 + .026 * passing))
        hips_angles = (.032, .041 * wave, -.052 * math.cos(t))
        chest_angles = (.020, -.061 * wave, .092 * math.cos(t))
        head_angles = (-.047 + .014 * passing, .019 * wave, -.032 * math.cos(t))
    elif climbing:
        root = Vector(mix((0, -.15, -.078), (.013, .008, -.019), stand))
        hips_angles = mix((-.065, 0, 0), (.012, -.016, .014), stand)
        chest_angles = mix((-.035, 0, 0), (0, 0, -.015), stand)
        head_angles = mix((.06, 0, 0), (-.018, 0, .047), stand)
    elif action == "fall":
        root.z = .046 + .023 * inhale
        hips_angles = (-.14, .046 * wave, 0)
        chest_angles = (.15, -.035 * wave, .04 * wave)
        head_angles = (-.09, .035 * wave, 0)
    elif action == "land":
        dip = smooth(0, .27, phase) * smooth(1, .27, phase)
        root.z = -.118 * dip
        hips_angles = (.13 * dip, 0, 0)
        chest_angles = (.20 * dip, 0, 0)
        head_angles = (-.16 * dip, 0, 0)
    elif action == "dangle":
        root.x = .047 * wave
        hips_angles = (-.07, .105 * wave, .07 * wave)
        chest_angles = (.055, .095 * wave, -.04 * wave)
        head_angles = (.12, -.03 * wave, -.04 * wave)
    elif action == "sit":
        root = Vector((0, .073 * lower, -.308 * lower))
        hips_angles = (-.15 * lower, 0, 0)
        chest_angles = (.17 * lower, 0, 0)
        head_angles = (.055 * lower, -.05 * lower, 0)

    rest = {bone.name: bone.matrix_local for bone in rig.data.bones}
    posed = {"root_motion": rest["root_motion"]}
    identity = Matrix.Identity(4)
    for name, angles in [("hips", hips_angles), ("spine", chest_angles), ("head", head_angles)]:
        bone = rig.data.bones[name]
        parent = bone.parent.name if bone.parent else None
        inherited = Matrix.Translation(root) if name == "hips" else posed[parent] @ rest[parent].inverted()
        pivot = bone.head_local
        rotation = Euler(angles).to_matrix().to_4x4()
        posed[name] = inherited @ Matrix.Translation(pivot) @ rotation @ Matrix.Translation(-pivot) @ rest[name]

    if prone:
        # Lower over the feet first, then counterbalance the forward torso
        # tilt with the hips. Solve the floor contacts after this transform.
        pivot = Vector((0, 0, .59))
        shift = Vector((0, .09 * crouch + .21 * plant - .04 * transfer,
                        -.20 * crouch + .085 * plant + .112 * transfer))
        tilt = Matrix.Rotation(.13 * crouch + 1.07 * plant + .34 * transfer, 4, "X")
        displacement = Matrix.Translation(pivot + shift) @ tilt @ Matrix.Translation(-pivot)
        posed = {name: displacement @ matrix for name, matrix in posed.items()}

    def point(bone, rest_point):
        return (posed[bone] @ rest[bone].inverted()) @ rest_point

    def aim(name, start, end, roll=0):
        bone = rig.data.bones[name]
        delta = (bone.tail_local - bone.head_local).rotation_difference(end - start)
        rotation = (delta @ rest[name].to_quaternion()).to_matrix().to_4x4()
        rotation @= Matrix.Rotation(roll, 4, "Y")
        rotation.translation = start
        posed[name] = rotation

    def palm_frame(direction, spread):
        along = direction.normalized()
        across = (spread - along * spread.dot(along)).normalized()
        return Matrix((along, across, along.cross(across))).transposed()

    hands_on_belly = action in {"idle", "walk", "think"}
    chest = posed["spine"] @ rest["spine"].inverted()
    # Solve the resting arms in chest space so breathing, stepping and the
    # crossfade between them all carry exactly the same palm contact points.
    arm_space = identity if hands_on_belly else chest
    for sign, lr in [(-1, "R"), (1, "L")]:
        hip, knee, ankle = (side(p, sign) for p in (HIP, KNEE, ANKLE))
        collar, shoulder, elbow, wrist = (side(p, sign) for p in (COLLAR, SHOULDER, ELBOW, WRIST))
        stride = (stride_phase + (0.5 if sign < 0 else 0)) % 1.0
        step = math.sin(math.tau * stride)
        foot = ankle.copy()
        foot_pitch = 0.0
        leg_pole = side((.12, -1, 0), sign)
        reach = point("spine", side((.304, -.558, 1.168), sign))
        fingers = side((-.69, -.41, -.38), sign)
        arm_pole = side((1, 0.09, -0.35), sign)
        if hands_on_belly or prone:
            reach = side((.374, -.527 + .003 * sign, 1.127 + .015 * sign), sign)
            fingers = side((-.95, -.46, -.285 + .025 * sign), sign)
            arm_pole = side((.62, .38, -1.), sign)
        if prone:
            foot.y += sign * .033
            swing = smooth(.81, .94, phase)
            rest_toes = smooth(.94, 1, phase)
            foot = foot.lerp(side((.36, .62, .155), sign), swing)
            # Clear the floor during the swing; only lower the toes once they
            # point back, so the foot cannot lever the belly off the ground.
            foot.z += .33 * math.sin(math.pi * swing)
            foot = foot.lerp(side((.34, .565, .130), sign), rest_toes)
            foot_pitch = 2.83 * swing - .35 * rest_toes
            leg_pole = leg_pole.lerp(side((.50, -.16, -1), sign), release)
            reach = (chest @ reach).lerp(side((.43, -.52, .071), sign), plant)
            fingers = (chest.to_3x3() @ fingers).lerp(side((.17, -1, -.08), sign), plant)
            arm_pole = (chest.to_3x3() @ arm_pole).lerp(side((1, .65, .30), sign), plant)
        elif action in {"idle", "think"}:
            foot.y += sign * .033
        elif action == "walk":
            # The stance foot cancels desktop travel after projection. A cycloid
            # brings it forward during swing with matching velocity at both ends.
            stance = STANCE_FRAMES / WALK_FRAMES
            # Medium-size speed, height and walk yaw in naiwa/pet.toml.
            travel = (WALK_FRAMES / FPS) * 42 / ((140 / HEIGHT) * math.sin(math.radians(66)))
            offset = travel * (stride - stance / 2)
            if stride >= stance:
                swing = (stride - stance) / (1 - stance)
                offset -= travel * (swing - math.sin(math.tau * swing) / math.tau)
                lift = math.sin(math.pi * swing) ** 2
                foot.z += .105 * lift
                foot_pitch = .18 * math.sin(math.tau * swing) * lift
            foot.y += offset
        elif climbing:
            hand_height, hand_clearance = climb_contact(stride)
            toe_height, toe_clearance = climb_contact((stride + .5) % 1)
            reach = side((.385, -.708 + .114 * hand_clearance, 1.415 + hand_height), sign)
            belly = chest @ side((.374, -.527 + .003 * sign, 1.127 + .015 * sign), sign)
            reach = reach.lerp(belly, stand)
            fingers = side((.04, -.61, .79), sign)
            arm_pole = side((1, -.18, -.36), sign)
            foot = side((.244, -.435 + .076 * toe_clearance, .148 + toe_height), sign)
            foot_pitch = lerp(.36, 0, stand)
            if crossing_top:
                standing_foot = ankle + Vector((0, sign * .033, 0))
                foot = foot.lerp(standing_foot, stand)
                # Pull the feet up to the corner before the body moves in over it.
                tuck = smooth(.13, .44, phase) * (1 - smooth(.57, .89, phase))
                foot.z += (.27 if sign > 0 else .19) * tuck
                foot.y += .10 * tuck
        elif action == "fall":
            reach = point("spine", side((.835, -.146 + .051 * step, 1.251 + .043 * step), sign))
            fingers = side((.83, -.27, -.21), sign)
            foot += side((.041, .115 + .061 * step, .095 + .041 * step), sign)
            foot_pitch = -.21
        elif action == "land":
            dip = smooth(0, .27, phase) * smooth(1, .27, phase)
            reach = point("spine", side((.43 + .19 * dip, -.47, 1.119), sign))
            fingers = side((.33 + .33 * dip, -.32, -.63), sign)
            foot.x += sign * .03
        elif action == "dangle":
            reach = point("spine", side((.643 + .020 * step, -.20 + .064 * step, .988), sign))
            fingers = side((.14, -.18, -1), sign)
            foot = point("hips", ankle) + side((.023, -.072 + .104 * step, .018 + .04 * step), sign)
            foot_pitch = -.26 + .13 * step
        elif action == "sit":
            foot.y -= .271 * lower
            foot.x += sign * .076 * lower
            foot.z += .021 * lower
            foot_pitch = -.31 * lower
            reach = point("spine", side((.304 + .038 * lower, -.558, 1.168 - .052 * lower), sign))

        start = point("hips", hip)
        joint, end = solve_joint(start, foot, (knee - hip).length,
                                 (ankle - knee).length, leg_pole)
        aim(f"thigh.{lr}", start, joint)
        aim(f"shin.{lr}", joint, end)
        name = f"foot.{lr}"
        posed[name] = Matrix.Rotation(foot_pitch, 4, "X") @ rest[name]
        posed[name].translation = end
        start = arm_space @ shoulder
        upper_length, lower_length = (elbow - shoulder).length, (wrist - elbow).length
        joint, _ = solve_joint(start, reach, upper_length, lower_length, arm_pole)
        raise_shoulder = (arm_space.to_3x3() @ (elbow - shoulder)).rotation_difference(joint - start)
        collar_name = f"collar.{lr}"
        anchor = arm_space @ collar
        rotation = Quaternion().slerp(raise_shoulder, 0.27)
        posed[collar_name] = rotation.to_matrix().to_4x4() @ arm_space @ rest[collar_name]
        posed[collar_name].translation = anchor
        start = point(collar_name, shoulder)
        joint, end = solve_joint(start, reach, upper_length, lower_length, arm_pole)
        aim(f"upper_arm.{lr}", start, joint)
        aim(f"forearm.{lr}", joint, end)
        hand = f"hand.{lr}"
        if hands_on_belly or prone:
            # Lay the palm against the flank, or turn it toward the floor to brace.
            bone = rig.data.bones[hand]
            bind = palm_frame(bone.tail_local - bone.head_local, side((1, .10, 0), sign))
            spread = side((.12, -.40, -1), sign)
            if prone:
                spread = (chest.to_3x3() @ spread).lerp(side((1, .10, 0), sign), plant)
            wrist_rotation = palm_frame(fingers, spread) @ bind.transposed()
            posed[hand] = wrist_rotation.to_4x4() @ rest[hand]
            posed[hand].translation = end
            if hands_on_belly:
                for segment in (collar_name, f"upper_arm.{lr}", f"forearm.{lr}", hand):
                    posed[segment] = chest @ posed[segment]
        else:
            aim(hand, end, end + fingers, sign * (.12 if climbing else -.09))
            if crossing_top:
                bone = rig.data.bones[hand]
                bind = palm_frame(bone.tail_local - bone.head_local, side((1, .10, 0), sign))
                spread = side((.12, -.40, -1), sign)
                belly_fingers = side((-.95, -.46, -.285 + .025 * sign), sign)
                belly_rotation = chest.to_3x3() @ palm_frame(belly_fingers, spread) @ bind.transposed()
                belly_rotation @= rest[hand].to_3x3()
                rotation = posed[hand].to_quaternion().slerp(belly_rotation.to_quaternion(), stand)
                posed[hand] = rotation.to_matrix().to_4x4()
                posed[hand].translation = end

    if crossing_top:
        forward = 2.45 * smooth(.51, .97, phase)
        lift = 1.98 * smooth(0, .60, phase)
        displacement = Matrix.Translation((0, -forward, lift))
        posed = {name: displacement @ matrix for name, matrix in posed.items()}

    for name, matrix in posed.items():
        pose_bone = rig.pose.bones[name]
        bone = pose_bone.bone
        parent = bone.parent.name if bone.parent else None
        pose_bone.matrix_basis = bone.convert_local_to_pose(
            matrix, rest[name], parent_matrix=posed[parent] if parent else identity,
            parent_matrix_local=rest[parent] if parent else identity, invert=True,
        )


def animate(rig, body, actions=ACTIONS):
    scene = bpy.context.scene
    scene.render.fps = FPS
    for name, frames, loop in actions:
        action = bpy.data.actions.new(name)
        action.use_fake_user = True
        rig.animation_data_create().action = action
        previous = {}
        for frame in range(frames + 1):
            phase = 0 if loop and frame == frames else frame / frames
            configure_pose(rig, name, phase)
            if name == "lie":
                # Keep the lowest contact on the standing floor throughout the descent.
                bpy.context.view_layer.update()
                mesh = body.evaluated_get(bpy.context.evaluated_depsgraph_get()).data
                lowest = min(vertex.co.z for vertex in mesh.vertices)
                root = rig.pose.bones["root_motion"]
                up = root.bone.matrix_local.to_3x3().inverted() @ Vector((0, 0, 1))
                root.location += up * (.005 - lowest)
            for bone in rig.pose.bones:
                quaternion = bone.rotation_quaternion
                if bone.name in previous and previous[bone.name].dot(quaternion) < 0:
                    quaternion.negate()
                previous[bone.name] = quaternion.copy()
                bone.keyframe_insert("rotation_quaternion", frame=frame + 1, group=bone.name)
                bone.keyframe_insert("location", frame=frame + 1, group=bone.name)
                bone.keyframe_insert("scale", frame=frame + 1, group=bone.name)
        for channel in action.layers[0].strips[0].channelbag(action.slots[0]).fcurves:
            for key in channel.keyframe_points:
                key.interpolation = "LINEAR"
    rig.animation_data.action = bpy.data.actions["idle"]
    scene.frame_end = ACTIONS[0][1] + 1
    scene.frame_set(1)


def render_previews(out, rig):
    scene = bpy.context.scene
    scene.render.engine = "CYCLES"
    scene.cycles.device = "CPU"
    scene.cycles.samples = 12
    scene.cycles.use_denoising = True
    scene.render.resolution_percentage = 100
    scene.view_settings.view_transform = "Standard"
    scene.world = bpy.data.worlds.new("Inspection environment")
    scene.world.color = (.33, .33, .33)
    scene.render.film_transparent = True

    def point_at(obj, focus):
        obj.rotation_euler = (Vector(focus) - obj.location).to_track_quat("-Z", "Y").to_euler()

    for name, position, watts, size in [
        ("Key", (0, -4, 5), 224, 4.0),
        ("Fill", (4, 0, 2.6), 132, 3.5),
        ("Rim", (-3, 3, 4.2), 176, 3.8),
    ]:
        light = bpy.data.lights.new(name, "AREA")
        light.energy, light.shape, light.size = watts, "DISK", size
        obj = bpy.data.objects.new(name, light)
        bpy.context.collection.objects.link(obj)
        obj.location = position
        point_at(obj, (0, 0, 1.10))
    camera = bpy.data.cameras.new("Inspection")
    camera.type, camera.ortho_scale = "ORTHO", 2.77
    view = bpy.data.objects.new("Inspection", camera)
    bpy.context.collection.objects.link(view)
    scene.camera = view

    def snap(filename, position, focus, resolution):
        scene.render.resolution_x, scene.render.resolution_y = resolution, resolution
        view.location = position
        point_at(view, focus)
        scene.render.filepath = str(out / filename)
        bpy.ops.render.render(write_still=True)

    rig.animation_data.action = None
    for bone in rig.pose.bones:
        bone.matrix_basis = Matrix.Identity(4)
    for name, position in [("front", (0, -6, 1.10)), ("left", (6, 0, 1.10)), ("back", (0, 6, 1.10))]:
        snap(f"rest-{name}.png", position, (0, 0, 1.10), 500)
    for name, frames, _ in ACTIONS:
        rig.animation_data.action = bpy.data.actions[name]
        phases = (.16, .46, .76, 1.0) if name in {"land", "sit", "lie", "think"} else (0, .25, .50, .75)
        for i, phase in enumerate(phases):
            scene.frame_set(1 + round(frames * phase))
            snap(f"{name}-{i + 1}.png", (3.5, -5.6, 1.45), (0, 0, 1.10), 300)
    rig.animation_data.action = bpy.data.actions["idle"]
    scene.frame_set(1)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--previews", action="store_true")
    parser.add_argument("--rebuild-lie", type=Path, metavar="SOURCE_BLEND",
                        help="replace only lie in the existing Naiwa art source")
    argv = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else sys.argv[1:]
    args = parser.parse_args(argv)
    args.out.mkdir(parents=True, exist_ok=True)
    blend_out = args.out / "naiwa.blend"
    if args.rebuild_lie:
        if args.rebuild_lie.resolve() == blend_out.resolve():
            parser.error("--out must not overwrite the source blend")
        bpy.ops.wm.open_mainfile(filepath=str(args.rebuild_lie.resolve()))
        rig = bpy.data.objects["Naiwa rig"]
        body = bpy.data.objects["Naiwa"]
        bpy.data.actions.remove(bpy.data.actions["lie"], do_unlink=True)
        animate(rig, body, (action for action in ACTIONS if action[0] == "lie"))
    else:
        bpy.ops.wm.read_factory_settings(use_empty=True)
        rig, body = rig_character()
        animate(rig, body)
    select(rig, body)
    bpy.ops.wm.save_as_mainfile(filepath=str(blend_out), compress=True)
    bpy.ops.export_scene.gltf(
        filepath=str(args.out / "model.glb"), export_format="GLB", use_selection=True,
        export_yup=True, export_normals=True, export_texcoords=False, export_image_format="NONE",
        export_vertex_color="ACTIVE", export_animation_mode="ACTIONS",
        export_optimize_animation_size=True, export_all_influences=False,
        export_anim_slide_to_zero=True, export_armature_object_remove=True,
    )
    if args.previews:
        render_previews(args.out, rig)


if __name__ == "__main__":
    main()
