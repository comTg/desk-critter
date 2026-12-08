struct Scene {
    center_clip: vec2<f32>,
    points_to_clip: vec2<f32>,
    yaw: vec2<f32>,
    shadow_extent_and_foot_offset: vec2<f32>,
}

@group(0) @binding(0) var<uniform> scene: Scene;

struct ArtVertex {
    @builtin(position) position: vec4<f32>,
    @location(0) color: vec4<f32>,
}

@vertex
fn art_vertex(@location(0) from_feet: vec2<f32>, @location(1) color: vec4<f32>) -> ArtVertex {
    let half_height = scene.shadow_extent_and_foot_offset.y;
    let points = from_feet * (2.0 * half_height) - vec2<f32>(0.0, half_height);
    return ArtVertex(vec4<f32>(scene.center_clip + points * scene.points_to_clip, 0.0, 1.0), color);
}

@fragment
fn art_fragment(in: ArtVertex) -> @location(0) vec4<f32> {
    return in.color;
}
