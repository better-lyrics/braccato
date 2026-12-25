// Reads a line's mask at a coarser scale without its mip levels. build.rs adds this to quad.wgsl and
// glow.wgsl, which both bind line_pages and line_sampler.

// Linear filtering at a 2 x 2 block's centre averages its four base texels.
// For a 4 x 4 block, average four such samples. Only SDR text masks take this
// path, which skips rounding to eight bits at the intermediate mip levels.
fn block_mask(uv: vec2<f32>, layer: i32, inv: vec2<f32>, width: f32) -> f32 {
    if width == 2.0 {
        return textureSampleLevel(line_pages, line_sampler, uv, layer, 0.0).r;
    }
    let diagonal = vec2<f32>(inv.x, -inv.y);
    return 0.25 * (
        textureSampleLevel(line_pages, line_sampler, uv - inv, layer, 0.0).r +
        textureSampleLevel(line_pages, line_sampler, uv + diagonal, layer, 0.0).r +
        textureSampleLevel(line_pages, line_sampler, uv - diagonal, layer, 0.0).r +
        textureSampleLevel(line_pages, line_sampler, uv + inv, layer, 0.0).r
    );
}

// Interpolate the four adjacent blocks on the same grid as a mip lookup.
fn filtered_mask(texel: vec2<f32>, layer: i32, size: vec2<f32>, width: f32) -> f32 {
    let inv = 1.0 / size;
    // Clamp on the mip grid so the page edge repeats a whole block.
    let at = clamp(texel / width - 0.5, vec2<f32>(0.0), size / width - 1.0);
    let uv = (floor(at) + 0.5) * width * inv;
    let dx = vec2<f32>(width * inv.x, 0.0);
    let dy = vec2<f32>(0.0, width * inv.y);
    let a = block_mask(uv, layer, inv, width);
    let b = block_mask(uv + dx, layer, inv, width);
    let c = block_mask(uv + dy, layer, inv, width);
    let d = block_mask(uv + dx + dy, layer, inv, width);
    let f = fract(at);
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}
