// One direction of a Gaussian blur over regions of the blur atlas (see `gpu.rs`).
//
// Each instance is a region: what was drawn there (a glowing word's lit letters, the note's filled
// part, a line) at a coarse scale, where sigma is between 1.5 and 3 texels. The pass blurs across,
// the next down. Texels are read exactly (no filtering), and only from inside the region, so regions
// packed side by side never bleed into one another.
//
// build.rs checks this file and translates it to GLSL ES 3.00 for WebGL2. The instance layout must
// match `BlurInstance` in gpu.rs.

struct Globals {
    // The atlas size in texels, which region rectangles are given in.
    viewport: vec2<f32>,
    // (1, 0) across or (0, 1) down.
    direction: vec2<f32>,
}

@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var source: texture_2d<f32>;

struct Instance {
    // The quad's corner, 0 or 1 on each axis.
    @location(0) corner: vec2<f32>,
    // x, y, width, height of the region, in atlas texels.
    @location(1) rect: vec4<f32>,
    // sigma in texels, then padding.
    @location(2) params: vec4<f32>,
}

struct Varyings {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) rect: vec4<f32>,
    @location(1) @interpolate(flat) params: vec4<f32>,
}

@vertex
fn vs_main(instance: Instance) -> Varyings {
    var out: Varyings;
    let pos = instance.rect.xy + instance.corner * instance.rect.zw;
    // Atlas texels to clip space. The atlas is a framebuffer, so its rows run bottom up, like clip space.
    let clip = pos / globals.viewport * 2.0 - 1.0;
    out.position = vec4<f32>(clip, 0.0, 1.0);
    out.rect = instance.rect;
    out.params = instance.params;
    return out;
}

// Beyond three sigma a Gaussian's weight is below 1%, and sigma is at most 3 texels here.
const MAX_REACH: i32 = 12;

// The texel `k` steps from `here`, or nothing outside the region.
fn tap(here: vec2<i32>, step: vec2<i32>, k: i32, low: vec2<i32>, high: vec2<i32>) -> vec4<f32> {
    let at = here + step * k;
    if all(at >= low) && all(at <= high) {
        return textureLoad(source, at, 0);
    }
    return vec4<f32>(0.0);
}

@fragment
fn fs_main(in: Varyings) -> @location(0) vec4<f32> {
    let sigma = max(in.params.x, 0.01);
    let step = vec2<i32>(globals.direction);
    let here = vec2<i32>(in.position.xy);
    let low = vec2<i32>(in.rect.xy);
    let high = vec2<i32>(in.rect.xy + in.rect.zw) - vec2<i32>(1, 1);
    let reach = min(i32(ceil(3.0 * sigma)), MAX_REACH);
    // Taps in pairs, either side of the centre. The weights exp(-k^2 / 2 sigma^2) follow from one
    // another by multiplying: each ratio is the last times exp(-1 / sigma^2), so no exp per tap.
    let falloff = exp(-1.0 / (sigma * sigma));
    var ratio = exp(-0.5 / (sigma * sigma));
    var weight = 1.0;
    var sum = tap(here, step, 0, low, high);
    var total = 1.0;
    for (var k = 1; k <= reach; k++) {
        weight *= ratio;
        ratio *= falloff;
        sum += weight * (tap(here, step, k, low, high) + tap(here, step, -k, low, high));
        total += 2.0 * weight;
    }
    return sum / total;
}
