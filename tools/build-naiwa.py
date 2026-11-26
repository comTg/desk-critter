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


FPS = 24
HEIGHT = 2.2
# Front half-width and left-view depth profile, in Blender units. Front is -Y.
PROFILE = [
    (0.41, 0.04, 0.008, 0.06),
    (0.46, 0.25, -0.21, 0.25),
    (0.52, 0.36, -0.39, 0.40),
    (0.63, 0.44, -0.51, 0.49),
    (0.80, 0.52, -0.57, 0.54),
    (0.99, 0.55, -0.59, 0.55),
    (1.17, 0.53, -0.55, 0.53),
    (1.34, 0.48, -0.47, 0.48),
    (1.50, 0.41, -0.36, 0.41),
    (1.64, 0.34, -0.30, 0.35),
    (1.77, 0.29, -0.30, 0.30),
    (1.86, 0.27, -0.36, 0.26),
    (1.91, 0.26, -0.40, 0.24),
    (1.94, 0.26, -0.41, 0.22),
    (2.02, 0.248, -0.37, 0.17),
    (2.10, 0.208, -0.32, 0.10),
    (2.16, 0.147, -0.26, 0.022),
    (2.194, 0.072, -0.193, -0.053),
    (HEIGHT, 0.001, -0.124, -0.122),
]
GOLD = (0.94, 0.70, 0.24)
CREAM = (0.98, 0.83, 0.58)
OLIVE = (0.42, 0.36, 0.17)
HIPS = (0.0, 0.02, 0.53)
SPINE = (0.0, 0.01, 0.91)
NECK = (0.0, -0.02, 1.52)
COLLAR = (0.258, -0.013, 1.529)
SHOULDER = (0.355, -0.013, 1.52)
ELBOW = (0.577, -0.073, 1.29)
WRIST = (0.754, -0.167, 1.061)
PALM = (0.811, -0.212, 0.975)
HIP = (0.255, 0.035, 0.556)
KNEE = (0.271, 0.005, 0.346)
ANKLE = (0.298, 0.037, 0.137)
TOE = (0.298, -0.229, 0.068)
ACTIONS = (
    ("idle", 36, True), ("walk", 18, True), ("climb", 20, True),
    ("fall", 24, True), ("land", 10, False), ("dangle", 28, True),
    ("sit", 20, False),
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
            ((0.245, 0.01, 1.58), (0.092, 0.128)),
            (SHOULDER, (0.136, 0.149)),
            ((0.461, -0.025, 1.44), (0.119, 0.121)),
            (ELBOW, (0.112, 0.100)),
            ((0.682, -0.126, 1.158), (0.089, 0.078)),
            (WRIST, (0.071, 0.059)),
            (PALM, (0.081, 0.050)),
            ((0.827, -0.222, 0.956), (0.043, 0.038)),
        ], sign))
        digits = [
            ((0.774, -0.218, 1.00), (0.732, -0.243, 0.956), (0.715, -0.246, 0.890), 0.031),
            ((0.801, -0.218, 0.979), (0.799, -0.242, 0.915), (0.829, -0.242, 0.823), 0.032),
            ((0.825, -0.209, 0.982), (0.851, -0.225, 0.921), (0.890, -0.225, 0.853), 0.029),
            ((0.843, -0.202, 0.990), (0.884, -0.204, 0.960), (0.934, -0.208, 0.914), 0.026),
        ]
        for start, middle, tip, radius in digits:
            end = Vector(tip)
            cap = end - (end - Vector(middle)).normalized() * radius
            parts.append(tube("Rounded finger", [
                (start, (radius, radius)),
                (middle, (radius, radius)),
                (cap, (radius * 0.90, radius * 0.90)),
                (tip, (0.003, 0.003)),
            ], sign, 12))
        parts.append(tube("Tapered leg", [
            ((0.229, 0.055, 0.727), (0.160, 0.200)),
            ((0.254, 0.040, 0.539), (0.155, 0.175)),
            (KNEE, (0.113, 0.122)),
            ((0.292, 0.028, 0.196), (0.072, 0.082)),
            (ANKLE, (0.066, 0.072)),
            ((0.300, 0.018, 0.067), (0.070, 0.080)),
        ], sign))
        parts.append(ellipsoid("Heel", side((0.304, -0.032, 0.068), sign),
                               (0.137, 0.163, 0.087)))
        for x, y, width, length in [(0.205, -0.151, 0.067, 0.158),
                                     (0.303, -0.164, 0.065, 0.172),
                                     (0.405, -0.129, 0.061, 0.158)]:
            parts.append(ellipsoid("Webbed toe", side((x, y, 0.058), sign),
                                   (width, length, 0.064)))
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
    decimate.ratio = min(1.0, 7640 / len(trunk.data.loop_triangles))
    bpy.ops.object.modifier_apply(modifier=decimate.name)
    refine_belly_color_boundary(trunk.data)
    min_z = min(v.co.z for v in trunk.data.vertices)
    for vertex in trunk.data.vertices:
        if vertex.co.z < min_z + 0.006:
            vertex.co.z = 0.0
    print(f"Fused source vertices: {source_vertices}; retopologized vertices: {len(trunk.data.vertices)}", flush=True)
    return trunk


def belly_oval(point):
    return math.hypot(point.x / 0.455, (point.z - 1.063) / 0.465)


def refine_belly_color_boundary(mesh):
    # Preserve a narrow color transition in the areas where a flat decimation
    # would leave long triangles crossing the oval.
    edit = bmesh.new()
    edit.from_mesh(mesh)
    for low, high in ((0.93, 1.07), (0.969, 1.021)):
        edges = []
        for edge in edit.edges:
            a, b = (v.co for v in edge.verts)
            if min(a.y, b.y) < -.21 and max(a.z, b.z) > .5 and min(a.z, b.z) < 1.6:
                limits = sorted((belly_oval(a), belly_oval(b)))
                if limits[0] < high and limits[1] > low:
                    edges.append(edge)
        bmesh.ops.subdivide_edges(edit, edges=edges, cuts=1, use_grid_fill=True)
    bmesh.ops.triangulate(edit, faces=edit.faces)
    edit.to_mesh(mesh)
    edit.free()


def make_eye(sign):
    center = side((0.159, -0.300, 2.050), sign)
    normal = side((0.50, -0.85, 0.14), sign).normalized()
    across = Vector((0, 0, 1)).cross(normal).normalized()
    up = normal.cross(across)
    angles = (0.012, .13, .26, .39, .48, .54, .59, .64, .73, .87, 1.04,
              1.23, 1.43, 1.58, 1.78, 2.03, 2.32, 2.65, 3.13)
    rows = [
        [center + normal * (0.058 * math.cos(phi))
         + math.sin(phi) * (0.065 * math.cos(theta) * across + 0.073 * math.sin(theta) * up)
         for theta in (math.tau * j / 24 for j in range(24))]
        for phi in angles
    ]
    obj = rings("Independent eye", rows)
    for vertex in obj.data.vertices:
        phi = angles[vertex.index // 24]
        iris = mix((0.59, 0.66, 0.39), (0.38, 0.48, 0.25), smooth(.66, 1.5, phi))
        color = mix((0.035, 0.035, 0.023), iris, smooth(.51, .62, phi))
        set_color(obj, vertex.index, color)
    return obj


def make_mouth():
    vertices = []
    for i in range(29):
        t = i / 14 - 1
        x, z = t * 0.106, 1.916 + 0.010 * t * t
        for dz in (-0.006, 0.006):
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
    for vertex in mesh.vertices:
        x, y, z = vertex.co
        x = abs(x)
        width, front, back = profile_at(z)
        torso_radius = math.hypot(x / width, (2 * y - front - back) / (back - front))
        progress = min(1.0, max(0.0, (x - 0.35) / 0.48))
        arm_y = lerp(-.015, -.214, progress)
        arm_z = lerp(1.53, .955, progress)
        arm_radius = math.hypot((y - arm_y) / .165, (z - arm_z) / .203)
        if x > .42 and .77 < z < 1.72 and torso_radius > 1.055 and arm_radius < 1.50:
            arm_vertices.append(vertex.index)
        elif x < .29 or z < .72 or z > 1.76 or torso_radius < .995 or arm_radius > 1.70:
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
            weights.append(smooth(-0.125, 0.125, torso - arm))
    return weights


def rig_character():
    body = make_body()
    for v in body.data.vertices:
        x, y, z = v.co
        belly = smooth(1.014, 0.975, belly_oval(v.co)) * smooth(-0.12, -0.29, y)
        gloves = smooth(0.718, 0.816, abs(x) + 0.15 * (1.04 - z))
        toes = smooth(0.20, 0.035, z)
        pigment = mix(GOLD, CREAM, belly)
        set_color(body, v.index, mix(pigment, OLIVE, max(gloves, toes)))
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

    bone("hips", HIPS, SPINE)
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
            leg = smooth(0.67, 0.45, z) * smooth(0.05, 0.15, x)
            spine = smooth(0.68, 1.09, z)
            head = smooth(1.47, 1.77, z)
            arm_point = Vector((x, y, z))
            forearm = smooth(-0.092, 0.086, (arm_point - elbow).dot(arm_direction))
            hand = smooth(-0.055, 0.058, (arm_point - wrist).dot(arm_direction))
            collar = 0.78 * smooth(0.163, 0.014, (arm_point - shoulder).dot(shoulder_direction))
            shin = smooth(0.43, 0.28, z)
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


def configure_pose(rig, action, phase):
    t = math.tau * phase
    wave = math.sin(t)
    inhale = 0.5 - 0.5 * math.cos(t)
    root = Vector((0, 0, 0))
    hips_angles = (0., 0., 0.)
    chest_angles = (0.0, 0.014 * wave, 0.016 * wave)
    head_angles = (0.006 * inhale, -0.025 * wave, -0.021 * wave)
    if action == "idle":
        root.z = .011 * inhale
        chest_angles = (-.015 * inhale, .013 * wave, .012 * wave)
    elif action == "walk":
        root = Vector((.031 * wave, -.024, -.057 + .027 * abs(wave)))
        hips_angles = (.11, -.055 * wave, .063 * wave)
        chest_angles = (.035, .028 * wave, -.105 * wave)
        head_angles = (-.096, -.018 * wave, .034 * wave)
    elif action == "climb":
        root = Vector((.055 * wave, -.007, .017 + .045 * abs(wave)))
        hips_angles = (.10, -.07 * wave, -.13 * wave)
        chest_angles = (.135, .05 * wave, .18 * wave)
        head_angles = (-.12, -.035 * wave, -.07 * wave)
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
        lower = smooth(0, 1, phase)
        root = Vector((0, .073 * lower, -.308 * lower))
        hips_angles = (-.15 * lower, 0, 0)
        chest_angles = (.17 * lower, 0, 0)
        head_angles = (.055 * lower, -.05 * lower, 0)

    rest = {bone.name: bone.matrix_local for bone in rig.data.bones}
    posed = {}
    identity = Matrix.Identity(4)
    for name, angles in [("hips", hips_angles), ("spine", chest_angles), ("head", head_angles)]:
        bone = rig.data.bones[name]
        parent = bone.parent.name if bone.parent else None
        inherited = posed[parent] @ rest[parent].inverted() if parent else Matrix.Translation(root)
        pivot = bone.head_local
        rotation = Euler(angles).to_matrix().to_4x4()
        posed[name] = inherited @ Matrix.Translation(pivot) @ rotation @ Matrix.Translation(-pivot) @ rest[name]

    def point(bone, rest_point):
        return (posed[bone] @ rest[bone].inverted()) @ rest_point

    def aim(name, start, end, roll=0):
        bone = rig.data.bones[name]
        delta = (bone.tail_local - bone.head_local).rotation_difference(end - start)
        rotation = (delta @ rest[name].to_quaternion()).to_matrix().to_4x4()
        rotation @= Matrix.Rotation(roll, 4, "Y")
        rotation.translation = start
        posed[name] = rotation

    for sign, lr in [(-1, "R"), (1, "L")]:
        hip, knee, ankle = (side(p, sign) for p in (HIP, KNEE, ANKLE))
        collar, shoulder, elbow, wrist = (side(p, sign) for p in (COLLAR, SHOULDER, ELBOW, WRIST))
        stride = (phase + (0.5 if sign < 0 else 0)) % 1.0
        step = math.sin(math.tau * stride)
        foot = ankle.copy()
        foot_pitch = 0.0
        reach = point("spine", side((.304, -.558, 1.168), sign))
        fingers = side((-.69, -.41, -.38), sign)
        arm_pole = side((1, 0.09, -0.35), sign)
        if action == "walk":
            if stride < .60:
                foot.y += lerp(-.178, .178, stride / .60)
            else:
                swing = (stride - .60) / .40
                foot.y += lerp(.178, -.178, smooth(0, 1, swing))
                foot.z += .130 * math.sin(math.pi * swing)
                foot_pitch = .28 * math.sin(math.tau * swing)
            reach = point("spine", side((.605, -.18 + .16 * step, 1.04 + .028 * step), sign))
            fingers = side((.15, -.09 - .22 * step, -1.0), sign)
        elif action == "climb":
            reach = point("spine", side((.405, -.50 + .066 * step, 1.56 + .29 * step), sign))
            fingers = side((.04, -.17, 1), sign)
            arm_pole = side((1, -.24, -.29), sign)
            foot = side((.265, -.196 - .05 * step, .15 + .17 * (1 - step)), sign)
            foot_pitch = .39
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
            reach = point("spine", side((.602 + .020 * step, -.19 + .064 * step, .988), sign))
            fingers = side((.14, -.18, -1), sign)
            foot = point("hips", ankle) + side((.023, -.072 + .104 * step, .018 + .04 * step), sign)
            foot_pitch = -.26 + .13 * step
        elif action == "sit":
            lower = smooth(0, 1, phase)
            foot.y -= .271 * lower
            foot.x += sign * .076 * lower
            foot.z += .021 * lower
            foot_pitch = -.31 * lower
            reach = point("spine", side((.304 + .038 * lower, -.558, 1.168 - .052 * lower), sign))

        start = point("hips", hip)
        joint, end = solve_joint(start, foot, (knee - hip).length,
                                 (ankle - knee).length, Vector((sign * .12, -1, 0)))
        aim(f"thigh.{lr}", start, joint)
        aim(f"shin.{lr}", joint, end)
        name = f"foot.{lr}"
        posed[name] = Matrix.Rotation(foot_pitch, 4, "X") @ rest[name]
        posed[name].translation = end
        start = point("spine", shoulder)
        upper_length, lower_length = (elbow - shoulder).length, (wrist - elbow).length
        joint, _ = solve_joint(start, reach, upper_length, lower_length, arm_pole)
        chest = posed["spine"] @ rest["spine"].inverted()
        raise_shoulder = (chest.to_3x3() @ (elbow - shoulder)).rotation_difference(joint - start)
        collar_name = f"collar.{lr}"
        anchor = point("spine", collar)
        rotation = Quaternion().slerp(raise_shoulder, 0.27)
        posed[collar_name] = rotation.to_matrix().to_4x4() @ chest @ rest[collar_name]
        posed[collar_name].translation = anchor
        start = point(collar_name, shoulder)
        joint, end = solve_joint(start, reach, upper_length, lower_length, arm_pole)
        aim(f"upper_arm.{lr}", start, joint)
        aim(f"forearm.{lr}", joint, end)
        aim(f"hand.{lr}", end, end + fingers, sign * (.12 if action == "climb" else -.09))

    for name, matrix in posed.items():
        pose_bone = rig.pose.bones[name]
        bone = pose_bone.bone
        parent = bone.parent.name if bone.parent else None
        pose_bone.matrix_basis = bone.convert_local_to_pose(
            matrix, rest[name], parent_matrix=posed[parent] if parent else identity,
            parent_matrix_local=rest[parent] if parent else identity, invert=True,
        )


def animate(rig):
    scene = bpy.context.scene
    scene.render.fps = FPS
    for name, frames, loop in ACTIONS:
        action = bpy.data.actions.new(name)
        action.use_fake_user = True
        rig.animation_data_create().action = action
        previous = {}
        for frame in range(frames + 1):
            phase = 0 if loop and frame == frames else frame / frames
            configure_pose(rig, name, phase)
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
        for i, phase in enumerate((0.16, .46, .76, 1.0) if name in {"land", "sit"} else (0, .25, .50, .75)):
            scene.frame_set(1 + round(frames * phase))
            snap(f"{name}-{i + 1}.png", (3.5, -5.6, 1.45), (0, 0, 1.10), 300)
    rig.animation_data.action = bpy.data.actions["idle"]
    scene.frame_set(1)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--previews", action="store_true")
    args = parser.parse_args(sys.argv[sys.argv.index("--") + 1:])
    args.out.mkdir(parents=True, exist_ok=True)
    bpy.ops.wm.read_factory_settings(use_empty=True)
    rig, body = rig_character()
    animate(rig)
    select(rig, body)
    bpy.ops.wm.save_as_mainfile(filepath=str(args.out / "naiwa.blend"), compress=True)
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
