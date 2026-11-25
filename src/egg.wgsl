struct Scene {
    center_clip: vec2<f32>,
    points_to_clip: vec2<f32>,
    yaw: vec2<f32>,
}

@group(0) @binding(0) var<uniform> scene: Scene;
@group(0) @binding(1) var matcap_sampler: sampler;
@group(0) @binding(2) var matcap: texture_2d<f32>;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) normal: vec3<f32>,
}

@vertex
fn vertex_main(@location(0) position: vec2<f32>, @location(1) normal: vec3<f32>) -> VertexOut {
    var out: VertexOut;
    out.position = vec4<f32>(scene.center_clip + position * scene.points_to_clip, 0.0, 1.0);
    out.normal = vec3<f32>(
        scene.yaw.x * normal.x + scene.yaw.y * normal.z,
        normal.y,
        scene.yaw.x * normal.z - scene.yaw.y * normal.x,
    );
    return out;
}

@fragment
fn fragment_main(in: VertexOut) -> @location(0) vec4<f32> {
    let normal = normalize(in.normal);
    let uv = normal.xy * vec2<f32>(0.48, -0.48) + vec2<f32>(0.5);
    // Covered samples are opaque. Resolving them with transparent black gives
    // premultiplied color at the silhouette in the surface's sRGB encoding.
    return vec4<f32>(textureSample(matcap, matcap_sampler, uv).rgb, 1.0);
}
