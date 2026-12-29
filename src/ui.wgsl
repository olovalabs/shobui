struct Vertex {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
    @location(1) unit: vec2f,
    @location(3) @interpolate(flat) color: vec4f,
    @location(4) @interpolate(flat) mode: u32,
    @location(6) @interpolate(flat) shape: vec4f,
}

@group(0) @binding(0) var pixels: texture_2d<f32>;
@group(0) @binding(1) var filtering: sampler;

@vertex
fn vs_main(
    @builtin(vertex_index) index: u32,
    @location(0) bounds: vec4f,
    @location(1) texture_rect: vec4f,
    @location(2) clip: vec4f,
    @location(3) shape: vec4f,
    @location(4) color: vec4f,
    @location(5) mode: u32,
) -> Vertex {
    let corners = array(vec2f(0, 0), vec2f(0, 1), vec2f(1, 0), vec2f(1, 1));
    // Clip before rasterization, keeping UVs and the rounded-corner coordinates
    // in the original rectangle's coordinate space.
    let ndc = clamp(bounds.xy + corners[index] * bounds.zw, clip.xy, clip.zw);
    let unit = (ndc - bounds.xy) / bounds.zw;
    return Vertex(vec4f(ndc, 0, 1), texture_rect.xy + unit * texture_rect.zw, unit, color, mode, shape);
}

@fragment
fn fs_main(input: Vertex) -> @location(0) vec4f {
    var color = input.color;
    if input.mode != 0u {
        let texel = textureSampleLevel(pixels, filtering, input.uv, 0);
        if input.mode == 1u {
            color.a *= texel.r;
        } else {
            color *= texel;
        }
    }
    let radius = input.shape.z;
    if radius > 0.0 {
        let half_size = input.shape.xy * 0.5;
        let q = abs((input.unit - 0.5) * input.shape.xy) - half_size + radius;
        let distance = length(max(q, vec2f(0))) + min(max(q.x, q.y), 0.0) - radius;
        color.a *= 1.0 - smoothstep(-input.shape.w, input.shape.w, distance);
    }
    return color;
}
