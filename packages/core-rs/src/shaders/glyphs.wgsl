fn clip_position(uv: vec2<f32>) -> vec2<f32> {
    return uv * vec2(2., -2.) + vec2(-1., 1.);
}

// Glyph outlines, cut into the rows of their masks. One triangle strip per
// mask. Every record is four words. The first one packs the page's size, and
// each instance after it is
//   x | y << 16, width | height << 16, first record of the outline,
//   channel | bits << 8 | (shift + 3) << 16
// An outline starts with where the records of each row start and end, counted
// from its own first one, two rows a record. Those hold two lines each:
//   left end | right end << 16, height for each pixel in between
// Ends are in steps, 1 << bits of them a pixel, and start at 2 on the outline's
// left edge. The mask starts `shift` quarters of a pixel to the right of that
// edge, so that every horizontal phase shares the records. The height is
// negative for a line which goes up, and zero after an odd one.

struct Vertex {
    @builtin(position) position: vec4<f32>,
    @location(0) local: vec2<f32>,
    // First record of the outline and the channel.
    @location(1) @interpolate(flat) source: vec2<u32>,
    @location(2) @interpolate(flat) step: f32,
};

@vertex
fn vs_main(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> Vertex {
    let glyph = load(i);
    let page = load(0u).x;
    let pixel = vec2(v & 1u, v >> 1u) * vec2(glyph.y & 0xffffu, glyph.y >> 16u);
    let uv = vec2<f32>(vec2(glyph.x & 0xffffu, glyph.x >> 16u) + pixel) / vec2<f32>(vec2(page & 0xffffu, page >> 16u));
    var out: Vertex;
    out.position = vec4<f32>(clip_position(uv), 0., 1.);
    out.source = vec2(glyph.z, glyph.w & 255u);
    out.step = 1. / f32(1u << ((glyph.w >> 8u) & 255u));
    out.local = vec2<f32>(pixel) + vec2(0.25 * f32(glyph.w >> 16u) - 0.75 + 2. * out.step, 0.);
    return out;
}

// What one line covers of the pixel, given how far its right side is.
fn cover(line: vec2<u32>, right: f32, step: f32) -> f32 {
    // How far that is from both ends, up to the pixel's left side, and the
    // area this leaves inside it below a slope of one.
    let reach = right - vec2(f32(line.x & 0xffffu), f32(line.x >> 16u)) * step;
    let inside = saturate(reach);
    let covered = inside * (reach - 0.5 * inside);
    return (covered.x - covered.y) * bitcast<f32>(line.y);
}

@fragment
fn fs_main(in: Vertex) -> @location(0) vec4<f32> {
    let channel = in.source.y;
    // A clear uses the same blend as coverage: nothing added, nothing kept.
    if channel == 5u { return vec4(0.); }
    // From the middle of the pixel to its right side.
    let right = in.local.x + 0.5;
    let y = u32(in.local.y);
    let rows = load(in.source.x + (y >> 1u));
    let row = in.source.x + select(rows.xy, rows.zw, (y & 1u) == 1u);
    var area = 0.;
    for (var i = row.x; i < row.y; i++) {
        let lines = load(i);
        area += cover(lines.xy, right, in.step) + cover(lines.zw, right, in.step);
    }
    let coverage = abs(area);
    // The destination factor is src-alpha. An alpha of zero replaces old coverage.
    if channel >= 3u { return vec4(vec3(coverage), select(1., 0., channel == 4u)); }
    var color = vec4(0., 0., 0., 1.);
    color[channel] = coverage;
    return color;
}
