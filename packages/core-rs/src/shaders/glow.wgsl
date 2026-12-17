// Small, single-colour text glows. One workgroup composites the source and
// filters a 32 x 24 tile. Keep the six-texel halo on both sides until the
// corresponding pass has consumed it. The two scalar arrays take 10.7 KiB.
@group(0) @binding(0) var<storage, read> data: array<vec4<f32>>;
@group(0) @binding(1) var pages: texture_2d_array<f32>;
@group(0) @binding(2) var linear_sampler: sampler;
@group(0) @binding(3) var result: texture_storage_2d<rgba16float, write>;
var<workgroup> source: array<f32, 1584>; // 44 x 36
var<workgroup> across: array<f32, 1152>; // 32 x 36

// Same ramp and page coordinates as quad.wgsl. All glyphs share one
// premultiplied colour, so we can apply it after both Gaussian passes.
fn ink(p: vec2<f32>, offset: u32, count: u32, inv: vec2<f32>, alpha: f32) -> f32 {
    var coverage = 0.;
    for (var i = 0u; i < count; i++) {
        let base = offset + i * 6u;
        let rect = data[base];
        let local = p - rect.xy;
        if all(local >= vec2(0.)) && all(local < rect.zw) {
            let uv = data[base + 1u];
            let ramp = data[base + 4u];
            let wave = data[base + 5u];
            let texel = mix(uv.xy, uv.zw, local / rect.zw);
            let mask = textureSampleLevel(pages, linear_sampler, texel * inv, i32(wave.z * 0.25), wave.w).r;
            let value = mask * clamp(dot(texel, ramp.xy) + ramp.z, 0., 1.);
            coverage = value + coverage * (1. - value * alpha);
        }
    }
    return coverage;
}

@compute @workgroup_size(256)
fn cs_main(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    // A BlurRegion per dirty job, followed by their contiguous Quad lists.
    let region = data[group.z * 2u];
    let params = data[group.z * 2u + 1u];
    let start = group.xy * vec2(32u, 24u);
    let size = vec2<u32>(region.zw);
    if any(start >= size) { return; }
    let block = min(size - start, vec2(32u, 24u));
    let sigma = max(params.x, 0.01);
    let offset = u32(params.y);
    let color = data[offset + 3u];
    let inv = 1. / vec2<f32>(textureDimensions(pages));
    let delta = vec2<i32>(start) - vec2<i32>(6);
    // The source is inset by three sigma. Neighbouring regions must
    // contribute zero even when the job is smaller than one tile.
    let pad = vec2<i32>(i32(floor(sigma * 3.)));
    for (var j = lane; j < 1584u; j += 256u) {
        let p = vec2<i32>(i32(j % 44u), i32(j / 44u)) + delta;
        var value = 0.;
        if all(p >= pad) && all(p < vec2<i32>(size) - pad) {
            value = ink(vec2<f32>(p) + region.xy + 0.5, offset, u32(params.z), inv, color.a);
        }
        source[j] = value;
    }
    workgroupBarrier();

    // The compositor bounds sigma to two texels. Mask taps beyond the
    // truncated kernel and normalize exactly as in blur.wgsl.
    let reach = ceil(3. * sigma);
    let factor = -0.5 / (sigma * sigma);
    let k = vec3(1., 2., 3.);
    let h = vec3(4., 5., 6.);
    let a = select(vec3(0.), exp(k * k * factor), k <= vec3(reach));
    let b = select(vec3(0.), exp(h * h * factor), h <= vec3(reach));
    let scale = 1. / (1. + 2. * dot(a + b, vec3(1.)));
    for (var j = lane; j < 1152u; j += 256u) {
        let p = j / 32u * 44u + j % 32u + 6u;
        var v = source[p];
        v += a.x * (source[p - 1u] + source[p + 1u]);
        v += a.y * (source[p - 2u] + source[p + 2u]);
        v += a.z * (source[p - 3u] + source[p + 3u]);
        v += b.x * (source[p - 4u] + source[p + 4u]);
        v += b.y * (source[p - 5u] + source[p + 5u]);
        v += b.z * (source[p - 6u] + source[p + 6u]);
        across[j] = v * scale;
    }
    workgroupBarrier();
    for (var j = lane; j < 768u; j += 256u) {
        let xy = vec2(j % 32u, j / 32u);
        if any(xy >= block) { continue; }
        let p = j + 6u * 32u;
        var v = across[p];
        v += a.x * (across[p - 32u] + across[p + 32u]);
        v += a.y * (across[p - 64u] + across[p + 64u]);
        v += a.z * (across[p - 96u] + across[p + 96u]);
        v += b.x * (across[p - 128u] + across[p + 128u]);
        v += b.y * (across[p - 160u] + across[p + 160u]);
        v += b.z * (across[p - 192u] + across[p + 192u]);
        textureStore(result, vec2<u32>(region.xy) + start + xy, color * (v * scale));
    }
}
