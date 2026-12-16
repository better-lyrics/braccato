// WebGL2 stores one vec4 per RGBA32F texel. Match Glyphs::WIDTH.
@group(0) @binding(0) var records: texture_2d<f32>;

fn record(index: u32) -> vec4<f32> {
    return textureLoad(records, vec2<i32>(i32(index & 511u), i32(index >> 9u)), 0);
}

// Texture row zero is at the bottom of the WebGL framebuffer.
fn clip_position(uv: vec2<f32>) -> vec2<f32> {
    return uv * 2. - 1.;
}
