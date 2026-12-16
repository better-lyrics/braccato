@group(0) @binding(0) var<storage, read> records: array<vec4<f32>>;

fn record(index: u32) -> vec4<f32> {
    return records[index];
}

fn clip_position(uv: vec2<f32>) -> vec2<f32> {
    return uv * vec2(2., -2.) + vec2(-1., 1.);
}
