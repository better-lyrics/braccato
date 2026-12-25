// The shader the renderer draws with: an instanced quad cut out of a texture.
//
// A quad reads a line in the line pages, an array texture whose red channel holds the text's
// coverage (see raster.rs), or the
// blur atlas, which holds glows and blurred lines already in colour (see gpu.rs). What a quad shows
// is decided per fragment from four numbers: the colour where it is unlit, the colour where it is
// lit, a ramp across the texture that says how lit each texel is, and which kind of texel it reads.
//
// build.rs validates this WGSL. The instance layout must
// match `Quad` in gpu.rs, attribute for attribute.

struct Globals {
    // The size of what is drawn into, in the units quad rectangles are given in: the canvas in CSS
    // pixels, or the blur atlas in texels.
    viewport: vec2<f32>,
    // How far in from the top and bottom edges the canvas fades in, in CSS pixels; 0 for no fade,
    // and in the atlas.
    fade: vec2<f32>,
    top: f32,
    height: f32,
    left: f32,
    hdr: f32,
    // With a negative top fade, two (position, opacity) pairs per vector.
    stops: array<vec4<f32>,5>,
    edge: vec4<f32>,
}

@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var line_pages: texture_2d_array<f32>;
@group(0) @binding(2) var line_sampler: sampler;
@group(0) @binding(3) var blur_atlas: texture_2d<f32>;
@group(0) @binding(4) var blur_sampler: sampler;

@group(0) @binding(5) var<uniform> palette: array<vec4f, 3>;

struct Instance {
    // x, y, width, height, in the units of `globals.viewport`.
    @location(1) rect: vec4<f32>,
    // u0, v0, u1, v1 in texels of the texture: of the page, or of the atlas.
    @location(2) uv: vec4<f32>,
    // Premultiplied colours where the ramp is 0 and where it is 1.
    @location(3) unlit: vec4<f32>,
    @location(4) lit: vec4<f32>,
    // lit = clamp(u * ramp.x + v * ramp.y + ramp.z + ramp.w * sin(u * wave.x + wave.y), 0, 1)
    @location(5) ramp: vec4<f32>,
    // wave.w: the mip level to read, 0 on the canvas, coarser when drawn into the blur atlas at a
    // fraction of the size. Negative values give the filter width in base texels.
    @location(6) wave: vec4<f32>,
}

struct Varyings {
    @builtin(position) position: vec4<f32>,
    // The fragment's position in texels of the texture.
    @location(0) texel: vec2<f32>,
    // The same for every fragment of a quad.
    @location(1) @interpolate(flat) unlit: vec4<f32>,
    @location(2) @interpolate(flat) lit: vec4<f32>,
    @location(3) @interpolate(flat) ramp: vec4<f32>,
    @location(4) @interpolate(flat) wave: vec4<f32>,
    // How far the fragment is from the top and the bottom edge, in fades: 1 or more is fully shown.
    @location(5) fade: vec2<f32>,
    @location(6) @interpolate(flat) edge: vec4f,
}

// Clip straight RGB to reference white on SDR, before coverage or blending.
fn output_color(c: vec4<f32>) -> vec4<f32> {
    return select(vec4<f32>(min(c.rgb, vec3<f32>(c.a)), c.a), c, globals.hdr > 0.0);
}

fn project(instance: Instance, vertex: u32) -> Varyings {
    let corner = vec2<f32>(f32(vertex & 1u), f32(vertex >> 1u));
    var out: Varyings;
    var local = corner;
    if instance.wave.z == -6.0 {
        let top = select(instance.ramp.xy, instance.ramp.zw, corner.x > 0.5);
        let bottom = select(instance.uv.zw, instance.uv.xy, corner.x > 0.5);
        local = select(top, bottom, corner.y > 0.5);
    }
    let pos = instance.rect.xy + local * instance.rect.zw;
    out.texel = mix(instance.uv.xy, instance.uv.zw, corner);
    out.unlit = output_color(ink_color(instance.unlit));
    out.lit = output_color(ink_color(instance.lit));
    out.edge = globals.edge;
    if globals.edge.r < 0. && instance.wave.y > 0. {
        out.edge = swatch_ink(u32(-globals.edge.r));
    }
    out.ramp = instance.ramp;
    out.wave = instance.wave;
    out.fade = vec2<f32>(pos.y, globals.viewport.y - pos.y) / max(globals.fade, vec2<f32>(1e-4));
    if globals.fade.x < 0.0 {
        out.fade.x = pos.y / max(globals.viewport.y, 1.0);
    } else if globals.fade.x == 0.0 {
        out.fade.x = 1.0;
    }
    if globals.fade.y <= 0.0 {
        out.fade.y = 1.0;
    }
    // y down to clip space, y up.
    let clip = vec2<f32>((pos.x - globals.left) / globals.viewport.x, (pos.y - globals.top) / globals.height) * 2.0 - 1.0;
    out.position = vec4<f32>(clip.x, -clip.y, 0.0, 1.0);
    return out;
}

@vertex
fn vs_affine(instance: Instance, @builtin(vertex_index) vertex: u32) -> Varyings {
    var glyph = instance;
    if instance.ramp.w <= -524288.0 && instance.wave.z > 0.0 {
        let packed = u32(-instance.ramp.w);
        let angle = f32(packed & 1023u) * 0.00613592315;
        let skew = tan((vec2<f32>(f32((packed >> 10u) & 127u), f32(packed >> 17u)) - 64.0) * 0.0232710567);
        let corner = vec2<f32>(f32(vertex & 1u), f32(vertex >> 1u));
        let d = (corner - 0.5) * instance.rect.zw;
        let v = d + d.yx * skew;
        let c = cos(angle);
        let s = sin(angle);
        glyph.rect = vec4<f32>(instance.rect.xy - d + vec2<f32>(c*v.x-s*v.y,s*v.x+c*v.y),instance.rect.zw);
        glyph.ramp.w = 0.0;
    }
    return project(glyph, vertex);
}

@vertex
fn vs_main(instance: Instance, @builtin(vertex_index) vertex: u32) -> Varyings {
    return project(instance, vertex);
}

fn fade(edges: vec2<f32>) -> f32 {
    var opacity = clamp(min(edges.x, edges.y), 0.0, 1.0);
    if globals.fade.x < 0.0 {
        var a = globals.stops[0].xy;
        opacity = globals.stops[4].w;
        for (var i = 1u; i < 10u; i++) {
            let pair = globals.stops[i / 2u];
            let b = select(pair.xy, pair.zw, i % 2u == 1u);
            if edges.x < b.x {
                opacity = mix(a.y, b.y, clamp((edges.x-a.x)/max(b.x-a.x,1e-6),0.0,1.0));
                break;
            }
            a = b;
        }
    }
    return opacity;
}

fn blurred(in: Varyings) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(blur_atlas));
    return textureSampleLevel(blur_atlas, blur_sampler, in.texel / size, 0.0);
}

// Positive distance is behind the crest, in units of the fill feather.
// Keep the soft front. Behind it, fade by time since the sweep passed.
fn edge_band(distance: f32, param: f32) -> f32 {
    if distance < 0.0 {
        return 1.0 - smoothstep(0.0, 1.0, -distance);
    }
    let packed = param - 1.0;
    let high = floor(packed / 4096.0);
    let slope = (packed - high * 4096.0) / 256.0;
    let bias = (high - 1024.0) / 256.0;
    let age = max(0.0, distance * slope * slope + bias * abs(bias));
    return exp2(-age);
}

// Edge tint inherits the ink's opacity.
fn tint(in: Varyings, coverage: f32) -> vec4<f32> {
    let ramp = dot(in.texel, in.ramp.xy) + in.ramp.z;
    var sung = in.lit;
    if in.wave.y > 0.0 {
        let edge = output_color(vec4<f32>(in.edge.rgb, 1.0));
        let band = edge_band(ramp - 1.0, in.wave.y);
        sung = vec4<f32>(mix(in.lit.rgb, edge.rgb * in.lit.a, in.edge.a * band), in.lit.a);
    }
    return mix(in.unlit, sung, clamp(ramp, 0.0, 1.0)) * coverage;
}

// Quad::text_or_blur guarantees a single mask sample at level zero or a finished blur.
// The texture coordinates and highlight ramp are affine across the quad. Interpolate
// both from the corners, leaving the clamp until after interpolation.
struct TextVaryings {
    @builtin(position) position: vec4<f32>,
    @location(0) uv_ramp: vec3<f32>,
    @location(1) @interpolate(flat) unlit: vec4<f32>,
    @location(2) @interpolate(flat) lit: vec4<f32>,
    @location(3) @interpolate(flat) layer: i32, // -1 for the blur atlas
    @location(4) fade: vec2<f32>,
}

@vertex
fn vs_text(instance: Instance, @builtin(vertex_index) vertex: u32) -> TextVaryings {
    let quad = project(instance, vertex);
    let blur = quad.wave.z == 3.0;
    let size = select(textureDimensions(line_pages), textureDimensions(blur_atlas), blur);
    let ramp = dot(quad.texel, quad.ramp.xy) + quad.ramp.z;
    var out: TextVaryings;
    out.position = quad.position;
    out.uv_ramp = vec3<f32>(quad.texel / vec2<f32>(size), ramp);
    out.unlit = quad.unlit;
    out.lit = quad.lit;
    out.layer = select(i32(quad.wave.z * 0.25), -1, blur);
    out.fade = quad.fade;
    return out;
}

@fragment
fn fs_text(in: TextVaryings) -> @location(0) vec4<f32> {
    if in.layer < 0 {
        return textureSampleLevel(blur_atlas, blur_sampler, in.uv_ramp.xy, 0.0) * fade(in.fade);
    }
    let coverage = textureSampleLevel(line_pages, line_sampler, in.uv_ramp.xy, in.layer, 0.0).r;
    return mix(in.unlit, in.lit, clamp(in.uv_ramp.z, 0.0, 1.0)) * coverage * fade(in.fade);
}

// HDR and trails also accept a plain mask or finished blur, but interpolate in
// texel space to keep the output identical to the full shader.
fn plain_text(in: Varyings) -> vec4<f32> {
    if in.wave.z == 3.0 {
        return blurred(in);
    }
    let size = vec2<f32>(textureDimensions(line_pages).xy);
    let layer = i32(in.wave.z * 0.25);
    let coverage = textureSampleLevel(line_pages, line_sampler, in.texel / size, layer, 0.0).r;
    return tint(in, coverage);
}

@fragment
fn fs_hdr_text(in: Varyings) -> @location(0) vec4<f32> {
    return plain_text(in) * fade(in.fade);
}

fn panel(in: Varyings) -> vec4<f32> {
    let half = in.ramp.xy;
    let radius = in.ramp.z;
    let q = abs(in.texel - half) - half + vec2<f32>(radius);
    // Inside the inset rectangle both corner shapes have zero corner
    // distance. A full pixel inside the border, only the fill contributes.
    if max(q.x, q.y) <= min(radius - max(in.ramp.w, 0.0) - 1.0, 0.0) {
        return in.unlit;
    }
    let outside = max(q, vec2<f32>(0.0));
    var corner = length(outside);
    if in.wave.x > 0.5 { corner = sqrt(length(outside * outside)); }
    let distance = corner + min(max(q.x, q.y), 0.0) - radius;
    let inside = clamp(0.5 - distance, 0.0, 1.0);
    let within_border = clamp(0.5 - distance - in.ramp.w, 0.0, 1.0);
    // `lit` is the border already over the fill.
    return mix(in.lit, in.unlit, within_border) * inside;
}

// A line background and its text stay in paint order in a single draw.
@fragment
fn fs_panels(in: Varyings) -> @location(0) vec4<f32> {
    if in.wave.z == 0.0 { return panel(in) * fade(in.fade); }
    return plain_text(in) * fade(in.fade);
}

@fragment
fn fs_main(in: Varyings) -> @location(0) vec4<f32> {
    return shade(in) * fade(in.fade);
}

// Clockwise from twelve o'clock. Work in the icon's 24-unit view box.
// Measure the nearest short segments in polar coordinates. A radial-only
// distance makes the stroke thinner on the steep sides of each wave.
fn ring(in: Varyings) -> vec4<f32> {
    let tau = 6.28318530718;
    let radius = 9.5;
    let r = length(in.texel);
    let aa = max(in.wave.x, 0.001);
    if abs(r - radius) > 1.1 + in.wave.w + aa { return vec4<f32>(0.0); }
    let end = in.ramp.x * tau;
    let angle = atan2(in.texel.x, -in.texel.y);
    let theta = select(angle, angle + tau, angle < 0.0);
    // Unwrap at the middle of the empty arc so both ends have round caps.
    let a = select(theta, theta - tau, theta > (end + tau) * 0.5);
    let gap = min(in.wave.y / radius, in.ramp.x * 100.0 / radius);
    let track_end = tau - gap;
    let track_start = min(track_end, end + gap);
    let track_a = select(theta, theta + tau, theta < end * 0.5);
    let along = track_a - clamp(track_a, track_start, track_end);
    let track_dist = length(vec2<f32>(along * radius, r - radius));
    let track = clamp(0.5 + (0.8 - track_dist) / aa, 0.0, 1.0)
        * clamp((track_end - track_start) * radius * 2.5, 0.0, 1.0);
    var dist2 = 100.0;
    var last = vec2<f32>(0.0);
    for (var i = -3; i <= 3; i++) {
        let t = clamp(a + f32(i) * 0.055, 0.0, end);
        let height = radius + in.ramp.z * sin(t * in.ramp.w - in.ramp.y);
        let point = vec2<f32>((t - a) * radius, height - r);
        let edge = point - last;
        let nearest = last + edge * clamp(-dot(last, edge) / max(dot(edge,edge), 0.000001), 0.0, 1.0);
        if i > -3 { dist2 = min(dist2, dot(nearest, nearest)); }
        last = point;
    }
    let arc = clamp(0.5 + (in.wave.w - sqrt(dist2)) / aa, 0.0, 1.0) * min(1.0, in.ramp.x * 200.0);
    return in.lit * arc + in.unlit * track * (1.0 - arc * in.lit.a);
}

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

fn shade(in: Varyings) -> vec4<f32> {
    // Keep the two common cases out of the branches for procedural shapes
    // and the note's moving wave. The kind is constant across the quad.
    if in.wave.z == 3.0 {
        return blurred(in);
    }
    let layer = floor(in.wave.z / 4.0);
    let kind = in.wave.z - layer * 4.0;
    let size = vec2<f32>(textureDimensions(line_pages).xy);
    if in.wave.z > 0.0 && kind == 1.0 && in.ramp.w == 0.0 {
        if in.wave.w < 0.0 {
            return tint(in, filtered_mask(in.texel, i32(layer), size, -in.wave.w));
        }
        // The red mask is the resting weight. A signed blend selects either neighbour.
        let mask = textureSampleLevel(line_pages, line_sampler, in.texel / size, i32(layer), in.wave.w);
        let coverage = mix(mask.r, select(mask.b, mask.g, in.wave.x > 0.0), abs(in.wave.x));
        return tint(in, coverage);
    }

    if in.wave.z == -6.0 { return in.unlit; }
    if in.wave.z == -4.0 { return mix(in.unlit, in.lit, dot(in.texel, in.ramp.xy)); }
    if in.wave.z == -5.0 {
        let r = length(in.texel);
        if r < in.ramp.x || r >= in.ramp.y { return vec4<f32>(0.0); }
        return mix(in.unlit, in.lit, (r - in.ramp.x) * in.ramp.z);
    }
    if in.wave.z == -3.0 { return ring(in); }
    if in.wave.z == 0.0 { return panel(in); }

    let texel = textureSampleLevel(line_pages, line_sampler, in.texel / size, i32(layer), in.wave.w);

    var ramp = dot(in.texel, in.ramp.xy) + in.ramp.z;
    if in.ramp.w != 0.0 {
        ramp += in.ramp.w * sin(select(in.texel.x, in.texel.y, in.ramp.x != 0.0) * in.wave.x + in.wave.y);
    }
    let lit = clamp(ramp, 0.0, 1.0);

    return mix(in.unlit, in.lit, lit) * texel.r;
}
