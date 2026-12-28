// Linear history, with encoded sRGB at the browser inputs and both canvas outputs.
// Bind only resources the selected entry point uses.
struct Params {
    motion: vec4f, // time, warp, saturation, dither
    light: vec4f,  // temporal blend, video, HDR highlight gain, HDR enabled
    grid: vec4f,   // width, sample count, percentile index, inverse width
    map: vec4f,    // inverse map size, inverse canvas size
    timing: vec4f, // now, dim transition, strength, palette blend (-1 skips palette)
    palette: vec4f, // inverse grid height, stability, cut detection, places in a video's texel to analyze, 4 more for a loop (-1 for a cover)
    brightness: f32, // fixed linear gain, independent of automatic dimming
    whole: f32, // whether a map texel takes all four of its places
    corner: vec2f, // from the middle of a map texel to the place this frame samples
    picture: vec2f, // scale and offset to a place in the blurred picture
    bend: vec2f,    // the same for the displacement, whose outer texels lie on the edges
    zoom: f32,      // of the finished picture, under a vignette that stays
    first: f32,     // whether nothing was on screen before
}
@group(0) @binding(0) var linearSampler: sampler;
@group(0) @binding(1) var source: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: Params;
@group(0) @binding(3) var history: texture_2d<f32>;
@group(0) @binding(4) var frame: texture_external;

// Where a dispatch writes its picture: the map, a step of the blur or the displacement.
@group(0) @binding(8) var into: texture_storage_2d<rgba16float, write>;

fn sampleAt(uv:vec2f) -> vec3f {
    return textureSampleLevel(source,linearSampler,uv,0.).rgb;
}
fn videoAt(uv:vec2f) -> vec3f {
    return decode(textureSampleBaseClampToEdge(frame,linearSampler,uv).rgb);
}
// One pixel, unfiltered. Filtering often needs a second cache line.
fn pixelAt(uv:vec2f) -> vec3f {
    return decode(textureLoad(frame,vec2u(uv*vec2f(textureDimensions(frame)))).rgb);
}
fn blend(at:vec2u,c:vec3f) {
    let old = textureLoad(history,at,0).rgb;
    textureStore(into,at,vec4f(mix(old,c,params.light.x),1.));
}
// A texel of the map is the average of four places in the frame.
fn spatial(uv: vec2f) -> vec3f {
    let d = params.map.xy * 0.25;
    let e = vec2f(d.x,-d.y);
    return 0.25*(videoAt(uv+d)+videoAt(uv-d)+videoAt(uv+e)+videoAt(uv-e));
}
// The map texel under the middle of a cell of the analysis grid, or right after it on an edge.
fn texelIn(cell: vec2f) -> vec2f {
    return floor((cell+.5)*vec2f(params.grid.w,params.palette.x)/params.map.xy+.001);
}
// The frame before it is blended with history, where its analysis will look. Only a fixed
// place gives still detail the same colors in every frame.
@group(0) @binding(9) var raw: texture_storage_2d<rgba16float, write>;
fn keep(id: vec2u,uv: vec2f) {
    if params.timing.z < 0. && params.timing.w < 0. { return; }
    let grid = vec2f(params.grid.w,params.palette.x);
    let cell = floor(uv/grid);
    if any(vec2u(texelIn(cell)) != id) { return; }
    var c: vec3f;
    if params.palette.w > 1. { c = spatial(uv); } else { c = videoAt((cell+.5)*grid); }
    textureStore(raw,id,vec4f(c,1.));
}
// All of a loop's frame, stored for when it comes around again. Dimming alone looks at one
// place and not at four, so that one's brightness goes along as the alpha.
fn keepAll(id: vec2u,uv: vec2f,c: vec3f) {
    let grid = vec2f(params.grid.w,params.palette.x);
    let cell = floor(uv/grid);
    var level = 255u;
    if all(vec2u(texelIn(cell)) == id) { level = levelOf(encode(videoAt((cell+.5)*grid))); }
    textureStore(raw,id,vec4f(c,f32(level)/255.));
}
// Nearly every sample of a large frame misses the cache. While history averages over
// many frames and the blur hides the rest, one place will do, all four of them in turn.
fn taken(uv: vec2f) -> vec3f {
    if params.whole == 1. { return spatial(uv); }
    return pixelAt(uv+params.corner);
}
@compute @workgroup_size(8,8) fn video(@builtin(global_invocation_id) id: vec3u) {
    let uv = (vec2f(id.xy)+.5)*params.map.xy;
    if any(uv > vec2f(1.)) { return; }
    let c = taken(uv);
    blend(id.xy,c);
    if params.palette.w > 4. { keepAll(id.xy,uv,c); } else { keep(id.xy,uv); }
}
// Only for the analysis.
@compute @workgroup_size(8,8) fn pick(@builtin(global_invocation_id) id: vec3u) {
    let uv = (vec2f(id.xy)+.5)*params.map.xy;
    if any(uv > vec2f(1.)) { return; }
    if params.palette.w > 4. { keepAll(id.xy,uv,taken(uv)); } else { keep(id.xy,uv); }
}
// A frame's map, stored for when the video comes around to it again.
@group(0) @binding(11) var kept: texture_storage_2d<rgba8unorm, write>;
@compute @workgroup_size(8,8) fn store(@builtin(global_invocation_id) id: vec3u) {
    let c = textureLoad(source,id.xy,0);
    textureStore(kept,id.xy,vec4f(encode(c.rgb),c.a));
}
// The map of a still cover, or of a frame that was kept.
@compute @workgroup_size(8,8) fn artwork(@builtin(global_invocation_id) id: vec3u) {
    let uv = (vec2f(id.xy)+.5)*params.map.xy;
    if all(uv < vec2f(1.)) { blend(id.xy,decode(sampleAt(uv))); }
}
// One workgroup builds the RGB and luminance histograms, with as many lanes as every
// device has. The reduction never leaves this command buffer. The first 48 bytes also
// feed lyric ink.
struct Analysis {
    colors: array<vec4f, 3>,
    dim: vec4f, // initial gain, target gain, start time, initialized
    held: array<vec4f, 2>, // unsmoothed winning accents in OKLab
    mean: vec4f,
    distribution: array<vec4f, 7>, // 24 hue sectors and four neutral lightness bands
}
@group(0) @binding(5) var<storage, read_write> result: Analysis;
@group(0) @binding(6) var<uniform> lighting: Analysis;
struct Bin { r: atomic<u32>, g: atomic<u32>, b: atomic<u32>, count: atomic<u32> }
var<workgroup> bins: array<Bin, 512>;
var<workgroup> levels: array<atomic<u32>, 256>;
var<workgroup> runs: array<atomic<u32>, 16>; // of 16 levels each
var<workgroup> sectors: array<atomic<u32>, 28>;
var<workgroup> sums: array<vec3f, 256>;
var<workgroup> previous: array<vec3f, 2>;
var<workgroup> cut: u32;
var<workgroup> primary: atomic<u32>;
var<workgroup> secondary: atomic<u32>;
var<workgroup> dominant: atomic<u32>;

fn gainAt(dim: vec4f) -> f32 {
    if dim.w == 0. { return 1.; }
    if params.timing.y == 0. { return dim.y; }
    let t = saturate((params.timing.x - dim.z) / params.timing.y);
    return mix(dim.x,dim.y,0.5 - 0.5 * cos(t * 3.14159265));
}
fn levelOf(pixel: vec3f) -> u32 {
    return u32(round(dot(round(255. * saturate(pixel)),vec3f(0.2126,0.7152,0.0722))));
}
fn addPixel(pixel: vec3f,level: u32) {
    atomicAdd(&levels[level],1u);
    if params.timing.w < 0. { return; }
    let rgb = vec3u(round(255. * saturate(pixel)));
    let i = (rgb.r >> 5u) * 64u + (rgb.g >> 5u) * 8u + (rgb.b >> 5u);
    atomicAdd(&bins[i].count,1u);
    atomicAdd(&bins[i].r,rgb.r);
    atomicAdd(&bins[i].g,rgb.g);
    atomicAdd(&bins[i].b,rgb.b);
}
fn swatch(i:u32) -> vec3f {
    return vec3f(vec3u(atomicLoad(&bins[i].r),atomicLoad(&bins[i].g),atomicLoad(&bins[i].b)))
        / (255. * f32(max(1u,atomicLoad(&bins[i].count))));
}
fn sector(c: vec3f) -> u32 {
    if length(c.yz) < .035 { return 24u + min(3u,u32(c.x*4.)); }
    return u32(floor(24.5 + atan2(c.z,c.y)*3.81971863)) % 24u;
}
// Mirror mediaColors.ts. Neighboring hues contribute to area without
// letting a lone saturated pixel inherit an entire gradient's score.
fn accent(c: vec3f, n: u32, h: u32, mean: vec3f) -> f32 {
    var support = f32(atomicLoad(&sectors[h]));
    if h < 24u {
        support += .5*f32(atomicLoad(&sectors[(h+23u)%24u])+atomicLoad(&sectors[(h+1u)%24u]));
    }
    let area = mix(f32(n),support,.4)/params.grid.y;
    let confidence = smoothstep(.01,.04,area);
    let vivid = saturate(length(c.yz)/.16);
    let light = smoothstep(.2,.62,c.x)*(1.-smoothstep(.88,1.,c.x));
    let contrast = saturate(distance(c,mean)/.3);
    let coverage = sqrt(saturate(area/.2));
    return confidence*(.4*vivid+.25*light+.2*coverage+.15*contrast);
}
fn rank(score: f32, i: u32, c: vec3f, slot: u32) -> u32 {
    let bonus = select(0.,params.palette.y,cut == 0u && distance(c,previous[slot]) < .065);
    return ((1u+u32(1000000.*score*(1.+bonus))) << 9u) | i;
}
fn reduce(lane:u32) {
    workgroupBarrier();
    atomicAdd(&runs[lane >> 4u],atomicLoad(&levels[lane]));
    workgroupBarrier();
    if params.timing.w >= 0. {
        var candidates: array<vec4f,2>;
        var groups: array<u32,2>;
        var sum = vec3f(0.);
        for (var k = 0u; k < 2u; k++) {
            let i = lane + k*256u;
            let n = atomicLoad(&bins[i].count);
            if n == 0u { continue; }
            atomicMax(&dominant,(n << 9u) | i);
            let c = lab(decode(swatch(i)));
            let h = sector(c);
            atomicAdd(&sectors[h],n);
            sum += c*f32(n);
            candidates[k] = vec4f(c,f32(n));
            groups[k] = h;
        }
        sums[lane] = sum;
        workgroupBarrier();
        for (var step = 128u; step > 0u; step >>= 1u) {
            if lane < step { sums[lane] += sums[lane+step]; }
            workgroupBarrier();
        }
        let mean = sums[0]/params.grid.y;
        if lane == 0u {
            // Compare raw consecutive distributions, never the eased colors.
            var change = 0.;
            for (var i = 0u; i < 7u; i++) {
                let h = 4u*i;
                let p = vec4f(vec4u(atomicLoad(&sectors[h]),atomicLoad(&sectors[h+1u]),
                    atomicLoad(&sectors[h+2u]),atomicLoad(&sectors[h+3u])))/params.grid.y;
                change += dot(abs(result.distribution[i]-p),vec4f(1.));
                result.distribution[i] = p;
            }
            let shift = distance(mean,result.mean.xyz);
            cut = u32(params.palette.z > 0. && (shift > .18 || (change > 1.3 && shift > .06)));
            result.mean = vec4f(mean,1.);
            previous[0] = result.held[0].xyz;
            previous[1] = result.held[1].xyz;
        }
        workgroupBarrier();
        for (var k = 0u; k < 2u; k++) {
            let c = candidates[k];
            if c.w == 0. { continue; }
            let score = accent(c.xyz,u32(c.w),groups[k],mean);
            candidates[k].w = score;
            if score > 0. { atomicMax(&primary,rank(score,lane+k*256u,c.xyz,0u)); }
        }
        workgroupBarrier();
        let winner = select(atomicLoad(&primary),atomicLoad(&dominant),atomicLoad(&primary)==0u);
        let first = lab(decode(swatch(winner & 511u)));
        for (var k = 0u; k < 2u; k++) {
            let c = candidates[k];
            let score = c.w * distance(c.xyz,first);
            if score > 0. { atomicMax(&secondary,rank(score,lane+k*256u,c.xyz,1u)); }
        }
        workgroupBarrier();
        if lane == 0u {
            if atomicLoad(&primary)==0u { atomicStore(&primary,winner); }
            if atomicLoad(&secondary)==0u { atomicStore(&secondary,winner); }
        }
    }
    if lane != 0u { return; }
    var count = 0u;
    var level = 0u;
    // The host supplies floor(0.9 * sample count). One lane walks the levels, and every
    // step waits for the last one, so skip whole runs first.
    let limit = u32(params.grid.z);
    for (; level < 240u; level += 16u) {
        let run = atomicLoad(&runs[level >> 4u]);
        if count + run > limit { break; }
        count += run;
    }
    for (; level < 255u; level++) {
        count += atomicLoad(&levels[level]);
        if count > limit { break; }
    }
    let light = f32(level) / 255.;
    if params.timing.z >= 0. {
        let gain = min(1., (1. - 0.8 * params.timing.z) / max(0.001,light));
        if result.dim.w == 0. || gain != result.dim.y {
            // The first picture starts out dimmed. Any other eases on from where it was.
            let first = params.first != 0.;
            result.dim = vec4f(select(gainAt(result.dim),gain,first), gain, params.timing.x, 1.);
        }
    }
    if params.timing.w >= 0. {
        let ids = vec3u(atomicLoad(&primary),atomicLoad(&secondary),atomicLoad(&dominant)) & vec3u(511u);
        let weight = select(params.timing.w,1.,cut != 0u);
        for (var i = 0u; i < 3u; i++) {
            var rgb = swatch(ids[i]);
            let fresh = lab(decode(rgb));
            if i < 2u { result.held[i] = vec4f(fresh,1.); }
            if weight < 1. {
                rgb = saturate(fromLab(mix(lab(decode(result.colors[i].rgb)),fresh,weight)));
            }
            let brightness = select(1., light, params.light.y > 0.);
            result.colors[i] = vec4f(rgb,mix(result.colors[i].a,brightness,weight));
        }
    }
}
@compute @workgroup_size(256)
fn analyze(@builtin(local_invocation_index) lane:u32) {
    let w = u32(params.grid.x);
    for (var i = lane; i < u32(params.grid.y); i += 256u) {
        let cell = vec2f(f32(i%w),f32(i/w));
        var uv = (cell+.5)*vec2f(params.grid.w,params.palette.x);
        if params.palette.w >= 0. { uv = (texelIn(cell)+.5)*params.map.xy; }
        let texel = textureSampleLevel(source,linearSampler,uv,0.);
        let pixel = encode(texel.rgb);
        addPixel(pixel,select(levelOf(pixel),u32(round(255.*texel.a)),params.palette.w == 5.));
    }
    reduce(lane);
}
// Kawarp's blur averages four samples a few times over, further apart each time, at
// 128 x 128. Every round is linear and treats the axes alike, so all of them together
// are one matrix for each axis (see blurKernel in background.js). Its rows are smooth
// enough to work with fewer texels in and out.
struct Kernel {
    cells: f32, // texels of the input
    taps: f32,  // longest run of inputs that matter to an output
    share: array<f32, 128>, // of each of the 128 samples in its cell
    rows: array<f32>,       // for each output its first input, then a weight for each tap
}
@group(0) @binding(7) var<storage, read> kernel: Kernel;

fn tinted(uv: vec2f) -> vec3f {
    let c = encode(sampleAt(uv));
    let dark = 1. - smoothstep(0.,0.5,dot(c,vec3f(0.299,0.587,0.114)));
    return mix(c,vec3f(0.157,0.157,0.235),dark*0.15);
}
@compute @workgroup_size(8,8) fn tint(@builtin(global_invocation_id) id: vec3u) {
    let step = 128u / u32(kernel.cells);
    let first = id.xy * step;
    var sum = vec3f(0.);
    for (var y = first.y; y < first.y + step; y++) {
        for (var x = first.x; x < first.x + step; x++) {
            sum += tinted((vec2f(vec2u(x,y)) + 0.5) / 128.) * kernel.share[x] * kernel.share[y];
        }
    }
    textureStore(into,id.xy,vec4f(sum,1.));
}
fn gather(at: vec2u, axis: vec2u) {
    let taps = u32(kernel.taps);
    let row = dot(at,axis) * (taps + 1u);
    let start = at * (1u - axis) + axis * u32(kernel.rows[row]);
    var sum = vec3f(0.);
    for (var i = 0u; i < taps; i++) {
        sum += textureLoad(source,start + axis * i,0).rgb * kernel.rows[row + 1u + i];
    }
    textureStore(into,at,vec4f(sum,1.));
}
@compute @workgroup_size(8,8) fn across(@builtin(global_invocation_id) id: vec3u) { gather(id.xy,vec2u(1,0)); }
@compute @workgroup_size(8,8) fn down(@builtin(global_invocation_id) id: vec3u) { gather(id.xy,vec2u(0,1)); }

// Kawarp's two-octave simplex domain warp, evaluated in bottom-up coordinates.
fn permute(x:vec3f) -> vec3f {
    let p = (x*34.+1.)*x;
    return p-floor(p/289.)*289.;
}
fn noise(v:vec2f)->f32 {
    let c = vec4f(0.211324865405187,0.366025403784439,-0.577350269189626,0.024390243902439);
    let cell = floor(v+dot(v,c.yy));
    let a = v-cell+dot(cell,c.xx);
    let step = select(vec2f(0,1),vec2f(1,0),a.x>a.y);
    let b = a+c.xx-step;
    let d = a+c.zz;
    let i = cell-floor(cell/289.)*289.;
    let p = permute(permute(i.y+vec3f(0.,step.y,1.))+i.x+vec3f(0.,step.x,1.));
    let m = max(vec3f(0.5)-vec3f(dot(a,a),dot(b,b),dot(d,d)),vec3f(0.));
    let x = 2.*fract(p*c.www)-1.;
    let h = abs(x)-0.5;
    let u = x-floor(x+0.5);
    let weights = (m*m)*(m*m)*(1.79284291400159-0.85373472095314*(u*u+h*h));
    return 130.*dot(weights,u*vec3f(a.x,b.x,d.x)+h*vec3f(a.y,b.y,d.y));
}
fn displacement(uv:vec2f) -> vec2f {
    let t = params.motion.x*0.05;
    let large = vec2f(noise(uv*0.35+vec2f(t,t*0.7)),noise(uv*0.35+vec2f(-t*0.8,t*0.5)+50.));
    let small = vec2f(noise(uv*0.9+vec2f(t*1.2,-t)+vec2f(100,0)),noise(uv*0.9+vec2f(-t,t*1.1)+vec2f(0,100)));
    return mix(large,small,0.35)*params.motion.y;
}
// The two noise octaves span less than one cell across the canvas, so work the
// displacement out at this many places a side and interpolate. Falloff, sampling, grain
// and the brightness transform still run at every pixel.
@compute @workgroup_size(8,8) fn displace(@builtin(global_invocation_id) id: vec3u) {
    textureStore(into,id.xy,vec4f(displacement(vec2f(id.xy)/(vec2f(textureDimensions(into))-1.)),0.,1.));
}
@group(0) @binding(10) var shifts: texture_2d<f32>;
struct Canvas {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
    // The same for every pixel: automatic dimming, and the fixed brightness as a
    // factor on encoded color.
    @location(1) @interpolate(flat) light: vec2f,
}
@vertex fn cover(@builtin(vertex_index) id: u32) -> Canvas {
    let uv = vec2f(f32((id << 1u) & 2u),f32(id & 2u));
    return Canvas(vec4f(uv*2.-1.,0.,1.),uv,vec2f(gainAt(lighting.dim),pow(params.brightness,1./2.4)));
}
// encode(decode(c) * linear) without a power for each channel. Above its toe sRGB
// is a power of 2.4 of c + 0.055, so scaling light only scales that sum. `encoded`
// is linear^(1/2.4). Where the two pieces meet this is off by 0.25/255 at the default
// brightness of 0.5, up to 1.4/255 at 0.1, and exact at 1.
fn scaleLight(c:vec3f,linear:f32,encoded:f32) -> vec3f {
    let toe = c*linear;
    let curve = (c+0.055)*encoded-0.055;
    return select(max(toe,curve),min(toe,curve),linear>1.);
}
@fragment fn output(v:Canvas) -> @location(0) vec4f {
    let center = v.uv-0.5;
    let near = center/params.zoom;
    let uv = near+0.5;
    let shift = textureSampleLevel(shifts,linearSampler,uv*params.bend.x+params.bend.y,0.).xy;
    let warped = uv+shift*(1.-smoothstep(0.,0.7,length(near)));
    let c = sampleAt(vec2f(warped.x,1.-warped.y)*params.picture.x+params.picture.y)*(1.-dot(center,center)*0.3);
    let gray = dot(c,vec3f(0.299,0.587,0.114));
    let p = fract(vec3f(floor(v.uv/params.map.zw),floor(params.motion.x*60.))*0.1031);
    let q = p+dot(p,p.zyx+31.32);
    let grain = (fract((q.x+q.y)*q.z)-0.5)*params.motion.w;
    let rgb = mix(vec3f(gray),c,params.motion.z)+grain;
    let base = select(saturate(rgb), max(rgb,vec3f(0.)), params.light.w > 0.5) * v.light.x;
    var gain = vec2f(1.);
    if params.light.z != 1. {
        gain.x = mix(1.,params.light.z,smoothstep(0.65,1.,gray));
        gain.y = pow(gain.x,1./2.4);
    }
    // Highlights stop at four times reference white before the fixed brightness.
    let lit = min(base,vec3f(1.8798/gain.y-0.055));
    return vec4f(scaleLight(lit,params.brightness*gain.x,v.light.y*gain.y),1.);
}
