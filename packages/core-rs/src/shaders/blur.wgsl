// One direction of a Gaussian blur over regions of the blur atlas (see `gpu.rs`).
//
// Each instance is a region: what was drawn there (a glowing word's lit letters, the note's filled
// part, a line) at a coarse scale, where sigma is between 1.5 and 3 texels. The pass blurs across,
// the next down. Texels are read exactly (no filtering), and only from inside the region, so regions
// packed side by side never bleed into one another.
//
// build.rs validates this source before wgpu passes it to WebGPU. The
// instance layout must match `BlurRegion` in gpu.rs.

struct Globals {
    // The atlas size in texels, which region rectangles are given in.
    viewport: vec2<f32>,
    // Match the 16-byte globals buffer.
    _padding: vec2<f32>,
}

@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var source: texture_2d<f32>;

struct Instance {
    // The quad's corner, 0 or 1 on each axis.
    @location(0) corner: vec2<f32>,
    // x, y, width, height of the region, in atlas texels, rows counted from the top.
    @location(1) rect: vec4<f32>,
    // sigma in texels, then the direction: (1, 0) across or (0, 1) down.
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
    // Atlas texels, rows down from the top, to clip space, y up. The fragment's position then
    // counts rows from the top too, as `rect` does.
    let clip = pos / globals.viewport * 2.0 - 1.0;
    out.position = vec4<f32>(clip.x, -clip.y, 0.0, 1.0);
    out.rect = instance.rect;
    out.params = instance.params;
    return out;
}

// Beyond three sigma a Gaussian's weight is below 1%, and sigma is at most 3 texels here.
const MAX_REACH: i32 = 12;

fn tap(at: vec2<i32>, low: vec2<i32>, high: vec2<i32>) -> vec4<f32> {
    // Outside the region counts as empty.
    if all(at >= low) && all(at <= high) {
        return textureLoad(source, at, 0);
    }
    return vec4<f32>(0.0);
}

@fragment
fn fs_main(in: Varyings) -> @location(0) vec4<f32> {
    let sigma = max(in.params.x, 0.01);
    let dir = vec2<i32>(i32(in.params.y), i32(in.params.z));
    let here = vec2<i32>(in.position.xy);
    let low = vec2<i32>(in.rect.xy);
    let high = vec2<i32>(in.rect.xy + in.rect.zw) - vec2<i32>(1, 1);
    let reach = min(i32(ceil(3.0 * sigma)), MAX_REACH);
    // The weights exp(-k^2 / 2 sigma^2) one from the next (GPU Gems 3, 40.3): each is the last
    // times a ratio, and each ratio the last times a constant.
    let inverse = 1.0 / (sigma * sigma);
    var weight = 1.0;
    var ratio = exp(-0.5 * inverse);
    let step = exp(-inverse);
    var sum = textureLoad(source, here, 0);
    var total = 1.0;
    for (var k = 1; k <= reach; k++) {
        weight *= ratio;
        ratio *= step;
        sum += weight * (tap(here - dir * k, low, high) + tap(here + dir * k, low, high));
        total += 2.0 * weight;
    }
    return sum / total;
}

// Only clear the jobs that will be redrawn. Other regions of the final
// texture are still valid and the canvas can sample them directly.
@fragment
fn fs_clear(in: Varyings) -> @location(0) vec4<f32> {
    return vec4<f32>(0.);
}
