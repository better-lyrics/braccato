// Upkeep of the line pages (see gpu.rs), which WebGPU has no single call for: clearing the space a
// line is placed in, margin included, and making the mip levels of that space.
//
// Both draw one triangle over the whole target, a level of one layer of the pages, and leave it to
// the scissor to keep to the line's space. The layer comes in as the instance index, so one bind
// group of the pages serves every layer.
//
// wgpu hands it to WebGPU as it is, or translates it for WebGL2; build.rs checks it first.

// One mip level of the pages, every layer: the level above the one drawn.
@group(0) @binding(0) var finer: texture_2d_array<f32>;

struct Varyings {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) layer: u32,
}

@vertex
fn vs_main(@builtin(vertex_index) vertex: u32, @builtin(instance_index) layer: u32) -> Varyings {
    var out: Varyings;
    // (-1, -1), (3, -1), (-1, 3): a triangle covering the target.
    let corner = vec2<f32>(f32((vertex << 1u) & 2u), f32(vertex & 2u));
    out.position = vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
    out.layer = layer;
    return out;
}

// Transparent: drawn without blending, it empties what is under it.
@fragment
fn fs_clear() -> @location(0) vec4<f32> {
    return vec4<f32>(0.0);
}

// The average of the 2 x 2 texels of the finer level this texel covers, as generating mipmaps does.
@fragment
fn fs_downsample(in: Varyings) -> @location(0) vec4<f32> {
    let at = vec2<i32>(in.position.xy) * 2;
    let layer = i32(in.layer);
    let sum = textureLoad(finer, at, layer, 0) + textureLoad(finer, at + vec2<i32>(1, 0), layer, 0)
        + textureLoad(finer, at + vec2<i32>(0, 1), layer, 0) + textureLoad(finer, at + vec2<i32>(1, 1), layer, 0);
    return sum * 0.25;
}
