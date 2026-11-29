struct Scene {
    center_clip: vec2<f32>,
    points_to_clip: vec2<f32>,
    yaw: vec2<f32>,
    shadow_extent_and_foot_offset: vec2<f32>,
    origin_and_scale: vec4<f32>,
    matcap_fill: f32,
    shadow_opacity: f32,
}

struct Skeleton {
    joints: array<mat4x4<f32>, 40>,
}

@group(0) @binding(0) var<uniform> scene: Scene;
@group(0) @binding(1) var matcap_sampler: sampler;
@group(0) @binding(2) var matcap: texture_2d<f32>;
@group(0) @binding(3) var<uniform> skeleton: Skeleton;

struct PetVertex {
    @builtin(position) position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) color: vec3<f32>,
}

fn rotate_y(v: vec3<f32>) -> vec3<f32> {
    let c = scene.yaw.x;
    let s = scene.yaw.y;
    return vec3<f32>(c * v.x + s * v.z, v.y, c * v.z - s * v.x);
}

@vertex
fn pet_vertex(
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
    @location(3) joints: vec4<u32>,
    @location(4) weights: vec4<f32>,
) -> PetVertex {
    let skin = skeleton.joints[joints.x] * weights.x
             + skeleton.joints[joints.y] * weights.y
             + skeleton.joints[joints.z] * weights.z
             + skeleton.joints[joints.w] * weights.w;
    let point = (skin * vec4<f32>(position, 1.0)).xyz - scene.origin_and_scale.xyz;
    let view = rotate_y(point) * scene.origin_and_scale.w;
    let projection = view.xy - vec2<f32>(0.0, scene.shadow_extent_and_foot_offset.y);

    // The cofactor matrix transforms normals as the inverse transpose does
    // after normalization, including under non-uniform joint scale.
    let cofactor_x = cross(skin[1].xyz, skin[2].xyz);
    let cofactor_y = cross(skin[2].xyz, skin[0].xyz);
    let cofactor_z = cross(skin[0].xyz, skin[1].xyz);
    let determinant = dot(skin[0].xyz, cofactor_x);
    let transformed = mat3x3<f32>(cofactor_x, cofactor_y, cofactor_z) * normal;
    let oriented = transformed * select(-1.0, 1.0, determinant >= 0.0);

    var out: PetVertex;
    out.position = vec4<f32>(
        scene.center_clip + projection * scene.points_to_clip, clamp(0.5 - view.z / 4096.0, 0.001, 0.999), 1.0,
    );
    out.normal = rotate_y(select(normal, oriented, dot(oriented, oriented) > 1e-12));
    out.color = color;
    return out;
}

@fragment
fn pet_fragment(in: PetVertex) -> @location(0) vec4<f32> {
    let normal = normalize(in.normal);
    let uv = normal.xy * vec2<f32>(0.48, -0.48) + vec2<f32>(0.5);
    let lighting = mix(textureSample(matcap, matcap_sampler, uv).r, 1.0, scene.matcap_fill);
    let linear = in.color * lighting;
    let srgb = select(linear * 12.92, pow(linear, vec3<f32>(1.0 / 2.4)) * 1.055 - 0.055, linear > vec3<f32>(0.0031308));
    // MSAA resolves opaque samples with transparent black at the silhouette.
    return vec4<f32>(srgb, 1.0);
}

struct ShadowVertex {
    @builtin(position) position: vec4<f32>,
    @location(0) offset: vec2<f32>,
}

@vertex
fn shadow_vertex(@builtin(vertex_index) index: u32) -> ShadowVertex {
    // A four-vertex triangle strip centered just under the model's bind pose base.
    let unit = vec2<f32>(f32(index & 1u), f32(index >> 1u)) * 2.0 - 1.0;
    let offset = unit * vec2<f32>(scene.shadow_extent_and_foot_offset.x, 9.0)
               - vec2<f32>(0.0, scene.shadow_extent_and_foot_offset.y + 2.0);
    var out: ShadowVertex;
    out.position = vec4<f32>(scene.center_clip + offset * scene.points_to_clip, 1.0, 1.0);
    out.offset = unit;
    return out;
}

@fragment
fn shadow_fragment(in: ShadowVertex) -> @location(0) vec4<f32> {
    let alpha = 0.29 * scene.shadow_opacity * (1.0 - smoothstep(0.0, 1.0, dot(in.offset, in.offset)));
    return vec4<f32>(vec3<f32>(0.06, 0.045, 0.035) * alpha, alpha);
}
