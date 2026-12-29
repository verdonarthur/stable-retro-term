@group(0) @binding(0) var image: texture_2d<f32>;
@group(0) @binding(1) var image_sampler: sampler;

struct Vertex {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vertex(@builtin(vertex_index) index: u32, @location(0) bounds: vec4<f32>,
          @location(1) uv: vec4<f32>) -> Vertex {
    let corners = array(vec2<f32>(0, 0), vec2<f32>(1, 0), vec2<f32>(0, 1), vec2<f32>(1, 1));
    let corner = corners[index];
    return Vertex(vec4<f32>(bounds.xy + corner * bounds.zw, 0, 1), uv.xy + corner * uv.zw);
}

@fragment
fn fragment(input: Vertex) -> @location(0) vec4<f32> {
    let color = textureSample(image, image_sampler, input.uv);
    return vec4<f32>(color.rgb * color.a, color.a);
}
