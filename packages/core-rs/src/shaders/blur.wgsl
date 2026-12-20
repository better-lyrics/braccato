// One direction of a Gaussian blur over regions of the blur atlas (see `gpu.rs`).
//
// Each instance is a region: what was drawn there (a glowing word's lit letters, the note's filled
// part, a line) at a coarse scale, where sigma is between 1.5 and 3 texels. The pass blurs across,
// the next down. A linear sample combines two adjacent taps inside the same region.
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
@group(0) @binding(2) var linear_sampler: sampler;

struct Instance {
    // x, y, width, height of the region, in atlas texels, rows counted from the top.
    @location(1) rect: vec4<f32>,
    // sigma in texels, then the direction: (1, 0) across or (0, 1) down.
    @location(2) params: vec4<f32>,
}

struct Varyings {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) bounds: vec4<f32>,
    @location(1) @interpolate(flat) direction: vec2<f32>,
    @location(2) @interpolate(flat) offsets: vec4<f32>,
    @location(3) @interpolate(flat) weights: vec4<f32>,
    @location(4) @interpolate(flat) centre_and_tail: vec2<f32>,
}

@vertex
fn vs_main(instance: Instance, @builtin(vertex_index) vertex: u32) -> Varyings {
    let corner = vec2<f32>(f32(vertex & 1u), f32(vertex >> 1u));
    var out: Varyings;
    let pos = instance.rect.xy + corner * instance.rect.zw;
    // Atlas texels, rows down from the top, to clip space, y up. The fragment's position then
    // counts rows from the top too, as `rect` does.
    let clip = pos / globals.viewport * 2.0 - 1.0;
    out.position = vec4<f32>(clip.x, -clip.y, 0.0, 1.0);
    // Each region has a transparent one-texel border outside the three-sigma
    // padding. The horizontal pass leaves the top and bottom rows transparent
    // for the vertical pass. Clamp to texel centres, never to a shared edge.
    // The atlas is power-of-two sized. Normalize the tap direction and
    // texel centre bounds here once per vertex, including the half texel
    // that keeps bilinear samples in this region.
    let scale = 1. / globals.viewport;
    out.bounds = vec4(instance.rect.xy + 0.5, instance.rect.xy + instance.rect.zw - 0.5) * scale.xyxy;
    out.direction = instance.params.yz * scale;

    // Compute the kernel at the corners instead of in every fragment. With
    // sigma <= 3 the largest kernel has four pairs and a ninth tap per side.
    let sigma = max(instance.params.x, 0.01);
    let reach = ceil(3.0 * sigma);
    let factor = -0.5 / (sigma * sigma);
    let odd = vec4(1., 3., 5., 7.);
    let even = odd + 1.;
    let a = select(vec4(0.), exp(odd * odd * factor), odd <= vec4(reach));
    let b = select(vec4(0.), exp(even * even * factor), even <= vec4(reach));
    let tail = select(0., exp(81. * factor), reach >= 9.);
    let total = 1. + 2. * (dot(a + b, vec4(1.)) + tail);
    // (a+b) * lerp(left, right, b/(a+b)) = a*left + b*right.
    out.offsets = odd + b / max(a + b, vec4(1e-20));
    out.weights = (a + b) / total;
    out.centre_and_tail = vec2(1., tail) / total;
    return out;
}

fn pair(here: vec2<f32>, delta: vec2<f32>, bounds: vec4<f32>) -> vec4<f32> {
    // Each fragment starts inside the region and both offsets are nonnegative.
    let lo = max(here - delta, bounds.xy);
    let hi = min(here + delta, bounds.zw);
    return textureSampleLevel(source, linear_sampler, lo, 0.)
         + textureSampleLevel(source, linear_sampler, hi, 0.);
}

@fragment
fn fs_main(in: Varyings) -> @location(0) vec4<f32> {
    let here = in.position.xy / vec2<f32>(textureDimensions(source));
    var sum = textureSampleLevel(source, linear_sampler, here, 0.) * in.centre_and_tail.x;
    // Fixed components let the compiler issue the first samples together,
    // without a loop and dynamically indexed varyings on every fragment.
    sum += in.weights.x * pair(here, in.direction * in.offsets.x, in.bounds);
    sum += in.weights.y * pair(here, in.direction * in.offsets.y, in.bounds);
    if in.weights.z > 0. {
        sum += in.weights.z * pair(here, in.direction * in.offsets.z, in.bounds);
    }
    if in.weights.w > 0. {
        sum += in.weights.w * pair(here, in.direction * in.offsets.w, in.bounds);
    }
    if in.centre_and_tail.y > 0. {
        sum += in.centre_and_tail.y * pair(here, in.direction * 9., in.bounds);
    }
    return sum;
}

// Only clear the jobs that will be redrawn. Other regions of the final
// texture are still valid and the canvas can sample them directly.
@fragment
fn fs_clear(in: Varyings) -> @location(0) vec4<f32> {
    return vec4<f32>(0.);
}
