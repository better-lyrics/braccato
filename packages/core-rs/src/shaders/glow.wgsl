// Small, single-colour text glows. One workgroup composites the source and
// filters a 16 x 24 tile. Keep the six-texel halo on both sides until the
// corresponding pass has consumed it. A sigma over two texels needs a halo
// of nine and takes tiles of 16 x 21, so that the three arrays stay below
// 8 KiB. Past that some GPUs run fewer workgroups at once.

// Compact glows never need the wide halo or filter a mask here. glow::plain
// sets this to six for them, which compiles both out.
const MAX_HALO = 9u;
@group(0) @binding(0) var<storage, read> data: array<vec4<f32>>;
@group(0) @binding(1) var line_pages: texture_2d_array<f32>;
@group(0) @binding(2) var line_sampler: sampler;
@group(0) @binding(3) var result: texture_storage_2d<rgba16float, write>;
@group(0) @binding(4) var<uniform> palette: array<vec4f, 3>;
var<workgroup> source: array<f32, (16u + 2u * MAX_HALO) * (30u + MAX_HALO)>; // 28 x 36 or 34 x 39
var<workgroup> across: array<f32, 16u * (30u + MAX_HALO)>;
var<workgroup> columns: array<u32, 16u + 2u * MAX_HALO>;

// Same ramp and page coordinates as quad.wgsl. All glyphs share one
// premultiplied colour, so we can apply it after both Gaussian passes.
// glow::pack adds the glyph's share of it to the ramp.
fn ink(p: vec2<f32>, offset: u32, inside: u32, size: vec2<f32>, alpha: f32) -> f32 {
    let inv = 1. / size;
    var coverage = 0.;
    var bits = inside;
    while bits != 0u {
        let i = firstTrailingBit(bits);
        bits &= bits - 1u;
        let base = offset + i * 6u;
        let rect = data[base];
        let local = p - rect.xy;
        if local.y >= 0. && local.y < rect.w {
            let uv = data[base + 1u];
            let ramp = data[base + 4u];
            let wave = data[base + 5u];
            let texel = mix(uv.xy, uv.zw, local / rect.zw);
            let layer = i32(wave.z * 0.25);
            var mask = 0.;
            if MAX_HALO > 6u && wave.w < 0. {
                mask = filtered_mask(texel, layer, size, -wave.w);
            } else {
                mask = textureSampleLevel(line_pages, line_sampler, texel * inv, layer, wave.w).r;
            }
            let value = mask * clamp(dot(texel, ramp.xy) + ramp.z, 0., 1.) * ramp.w;
            coverage = value + coverage * (1. - value * alpha);
        }
    }
    return coverage;
}

@compute @workgroup_size(128)
fn cs_main(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    // pack() emits one header per occupied tile, followed by shared glyph lists.
    let region = data[group.x * 2u];
    let params = data[group.x * 2u + 1u];
    let tile = u32(params.w) & 255u;
    let sigma = max(params.x, 0.01);
    let wide = MAX_HALO > 6u && sigma > 2.;
    let halo = select(6u, 9u, wide);
    let width = 16u + 2u * halo;
    let height = select(24u, 21u, wide);
    let start = vec2(tile & 15u, tile >> 4u) * vec2(16u, height);
    let size = vec2<u32>(region.zw);
    let block = min(size - start, vec2(16u, height));
    let offset = u32(params.y);
    let ink_rgb = ink_color(data[offset + 3u]);
    let color = select(min(ink_rgb,vec4f(ink_rgb.a)),ink_rgb,params.w >= 256.);
    let pages = vec2<f32>(textureDimensions(line_pages));
    let delta = vec2<i32>(start) - vec2(i32(halo));

    // Every row samples the same x coordinates. Share the horizontal
    // tests, then consume the set bits in draw order (at most 16 glyphs).
    if lane < width {
        let x = f32(i32(lane) + delta.x) + region.x + 0.5;
        var bits = 0u;
        for (var i = 0u; i < u32(params.z); i++) {
            let rect = data[offset + i * 6u];
            let local = x - rect.x;
            if local >= 0. && local < rect.z { bits |= 1u << i; }
        }
        columns[lane] = bits;
    }
    workgroupBarrier();

    // The source is inset by three sigma on each side.
    // Both filters can leave missing source rows at the workgroup's
    // initial zero. Only the vertical pass spreads ink across rows.
    let pad = i32(floor(sigma * 3.));
    let first = u32(max(0, pad - delta.y));
    let limit = u32(clamp(i32(size.y) - pad - delta.y, 0, i32(height + 2u * halo)));
    for (var j = lane + first * width; j < limit * width; j += 128u) {
        let p = vec2<i32>(i32(j % width), i32(j / width)) + delta;
        if p.x >= pad && p.x < i32(size.x) - pad {
            source[j] = ink(vec2<f32>(p) + region.xy + 0.5, offset, columns[j % width], pages, color.a);
        }
    }
    workgroupBarrier();

    // glow::fits bounds sigma to three texels. Mask taps beyond the
    // truncated kernel and normalize exactly as in blur.wgsl.
    let reach = ceil(3. * sigma);
    let factor = -0.5 / (sigma * sigma);
    let k = vec3(1., 2., 3.);
    let h = vec3(4., 5., 6.);
    let l = vec3(7., 8., 9.);
    let a = select(vec3(0.), exp(k * k * factor), k <= vec3(reach));
    let b = select(vec3(0.), exp(h * h * factor), h <= vec3(reach));
    let c = select(vec3(0.), exp(l * l * factor), vec3(wide) & (l <= vec3(reach)));
    let scale = 1. / (1. + 2. * dot(a + b + c, vec3(1.)));
    for (var j = lane + first * 16u; j < limit * 16u; j += 128u) {
        let p = j / 16u * width + j % 16u + halo;
        var v = source[p];
        v += a.x * (source[p - 1u] + source[p + 1u]);
        v += a.y * (source[p - 2u] + source[p + 2u]);
        v += a.z * (source[p - 3u] + source[p + 3u]);
        v += b.x * (source[p - 4u] + source[p + 4u]);
        v += b.y * (source[p - 5u] + source[p + 5u]);
        v += b.z * (source[p - 6u] + source[p + 6u]);
        if wide {
            v += c.x * (source[p - 7u] + source[p + 7u]);
            v += c.y * (source[p - 8u] + source[p + 8u]);
            v += c.z * (source[p - 9u] + source[p + 9u]);
        }
        across[j] = v * scale;
    }
    workgroupBarrier();

    // Each lane writes three adjacent rows. Their 39 taps share just
    // 15 samples, and 57 taps share 21. Keep the same pairings and
    // accumulation order as above.
    let xy = vec2(lane % 16u, (lane / 16u) * 3u);
    if any(xy >= block) { return; }
    let p = (xy.y + halo) * 16u + xy.x;
    let r0 = rows(p - 96u);
    let r1 = rows(p - 48u);
    let r2 = rows(p);
    let r3 = rows(p + 48u);
    let r4 = rows(p + 96u);
    var v = r2;
    v += a.x * (vec3(r1.z, r2.xy) + vec3(r2.yz, r3.x));
    v += a.y * (vec3(r1.yz, r2.x) + vec3(r2.z, r3.xy));
    v += a.z * (r1 + r3);
    v += b.x * (vec3(r0.z, r1.xy) + vec3(r3.yz, r4.x));
    v += b.y * (vec3(r0.yz, r1.x) + vec3(r3.z, r4.xy));
    v += b.z * (r0 + r4);
    if wide {
        let above = rows(p - 144u);
        let below = rows(p + 144u);
        v += c.x * (vec3(above.z, r0.xy) + vec3(r4.yz, below.x));
        v += c.y * (vec3(above.yz, r0.x) + vec3(r4.z, below.xy));
        v += c.z * (above + below);
    }
    let at = vec2<u32>(region.xy) + start + xy;
    textureStore(result, at, color * (v.x * scale));
    if xy.y + 1u < block.y { textureStore(result, at + vec2(0u, 1u), color * (v.y * scale)); }
    if xy.y + 2u < block.y { textureStore(result, at + vec2(0u, 2u), color * (v.z * scale)); }
}

fn rows(p: u32) -> vec3<f32> {
    return vec3(across[p], across[p + 16u], across[p + 32u]);
}
