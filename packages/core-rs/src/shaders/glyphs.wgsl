@group(0) @binding(0) var<storage, read> records: array<vec4<u32>>;

fn record(index: u32) -> vec4<f32> {
    return bitcast<vec4<f32>>(records[index]);
}

fn clip_position(uv: vec2<f32>) -> vec2<f32> {
    return uv * vec2(2., -2.) + vec2(-1., 1.);
}

// Scaled glyph edges in font coordinates. One triangle strip per mask.

struct Vertex {
    @builtin(position) position: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) @interpolate(flat) edges: vec2<u32>,
    @location(2) @interpolate(flat) origin: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> Vertex {
    let rect = record(1u + i * 2u);
    let info = record(2u + i * 2u);
    let pixel = vec2<f32>(f32(v & 1u), f32(v >> 1u)) * rect.zw;
    let uv = (rect.xy + pixel) / record(0u).xy;
    var out: Vertex;
    out.position = vec4<f32>(clip_position(uv), 0., 1.);
    out.local = pixel * vec2(1., -1.);
    out.edges = vec2<u32>(info.xy);
    out.origin = info.zw;
    return out;
}

fn contribution(edge: vec4<f32>, x: f32) -> f32 {
    let l = edge.x - x;
    let r = edge.y - x;
    // The signed height times the average width of the trapezoid
    // inside the pixel, corrected for its left and right overhang.
    let mid = 1. - 0.5 * (clamp(l, 0., 1.) + clamp(r, 0., 1.));
    let overhang = max(-l, 0.) * (1. - mid) - max(r - 1., 0.) * mid;
    return edge.z * mid + edge.w * overhang;
}

@fragment
fn fs_main(in: Vertex) -> @location(0) vec4<f32> {
    // Record zero holds the page dimensions, never an outline. A zero
    // reference clears this rectangle using the same blend as coverage.
    if in.edges.x == 0u { return vec4(0.); }
    let row = u32(-in.local.y);
    // One word per row. Its low half is a record offset relative to the
    // outline and the high half is the number of crossings on this row.
    let band = records[in.edges.x + row / 4u][row % 4u];
    let first = in.edges.x + (band & 0xffffu);
    let channel = in.edges.y;
    let x = floor(in.local.x) + in.origin.x;
    var area = 0.;
    // Load two edges at a time but accumulate in contour order. A row can
    // have an odd number of edges at a join or a horizontal tangent.
    let end = first + (band >> 16u);
    var i = first;
    for (; i + 1u < end; i += 2u) {
        area += contribution(record(i), x);
        area += contribution(record(i + 1u), x);
    }
    if i < end {
        area += contribution(record(i), x);
    }
    let coverage = abs(area);
    // The destination factor is src-alpha. An alpha of zero replaces old coverage.
    if channel >= 3u { return vec4(vec3(coverage), select(1., 0., channel == 4u)); }
    var color = vec4(0., 0., 0., 1.);
    color[channel] = coverage;
    return color;
}
