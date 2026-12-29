@group(0) @binding(0) var image: texture_2d<f32>;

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

fn premultiplied(texel: vec2<i32>) -> vec4<f32> {
    let last = vec2<i32>(textureDimensions(image)) - 1;
    let color = textureLoad(image, clamp(texel, vec2<i32>(0), last), 0);
    return vec4<f32>(color.rgb * color.a, color.a);
}

// A sampler would mix the colors of transparent pixels into the edges.
@fragment
fn fragment(input: Vertex) -> @location(0) vec4<f32> {
    let position = input.uv * vec2<f32>(textureDimensions(image)) - 0.5;
    let texel = vec2<i32>(floor(position));
    let blend = fract(position);
    let top = mix(premultiplied(texel), premultiplied(texel + vec2<i32>(1, 0)), blend.x);
    let bottom = mix(premultiplied(texel + vec2<i32>(0, 1)),
                     premultiplied(texel + vec2<i32>(1, 1)), blend.x);
    return mix(top, bottom, blend.y);
}
