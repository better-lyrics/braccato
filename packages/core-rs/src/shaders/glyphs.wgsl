@group(0) @binding(0) var<storage, read> records: array<vec4<f32>>;

fn record(index: u32) -> vec4<f32> {
    return records[index];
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

@fragment
fn fs_main(in: Vertex) -> @location(0) vec4<f32> {
    let band = vec2<u32>(record(in.edges.x + u32(-in.local.y * 0.25)).xy);
    let first = in.edges.x + band.x;
    let channel = in.edges.y;
    let pixel = floor(in.local) + in.origin;
    var area = 0.;
    for (var i = first; i < first + band.y; i++) {
        let edge = record(i);
        let a = edge.xy - pixel;
        let b = edge.zw - pixel;
        let lo = max(min(a.y, b.y), 0.);
        let hi = min(max(a.y, b.y), 1.);
        if hi <= lo { continue; }
        // Integrate the signed area to the right of this edge inside the
        // pixel. Opposite winding cancels counters, e.g. the hole in "o".
        let xs = a.x + (vec2(lo, hi) - a.y) * ((b.x-a.x)/(b.y-a.y));
        let l = min(xs.x, xs.y);
        let r = max(xs.x, xs.y);
        let span = max(r-l, 0.000001);
        let before = clamp(-l / span, 0., 1.);
        let after = clamp((r-1.) / span, 0., 1.);
        let mid = 1. - 0.5 * (clamp(l, 0., 1.) + clamp(r, 0., 1.));
        area += sign(b.y-a.y) * (hi-lo) * (before + (1.-before-after) * mid);
    }
    let coverage = abs(area);
    if channel == 3u { return vec4(vec3(coverage), 1.); }
    var color = vec4(0., 0., 0., 1.);
    color[channel] = coverage;
    return color;
}
