// Linear history, with encoded sRGB at the browser inputs and both canvas outputs.
// Bind only resources the selected entry point uses.
struct Params {
    motion: vec4f, // time, warp, saturation, dither
    light: vec4f,  // temporal blend, video, HDR highlight gain, HDR enabled
    grid: vec4f,   // width, sample count, percentile index, inverse width
    map: vec4f,    // inverse map size, inverse canvas size
    timing: vec4f, // now, dim transition, strength, palette blend (-1 skips palette)
    palette: vec4f, // inverse grid height, stability, cut detection, filtered direct input
}
@group(0) @binding(0) var linearSampler: sampler;
@group(0) @binding(1) var source: texture_2d<f32>;
@group(0) @binding(2) var<uniform> params: Params;
@group(0) @binding(3) var history: texture_2d<f32>;
@group(0) @binding(4) var frame: texture_external;

struct Vertex {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
    @location(1) @interpolate(flat) offset: f32,
}
@vertex fn vertex(@builtin(vertex_index) id: u32, @builtin(instance_index) step: u32) -> Vertex {
    let uv = vec2f(f32((id << 1u) & 2u), f32(id & 2u));
    return Vertex(vec4f(uv * vec2f(2,-2) + vec2f(-1,1), 0, 1), uv, f32(step) + 0.5);
}

fn decode(c:vec3f) -> vec3f {
    return select(pow((max(c,vec3f(0.))+0.055)/1.055,vec3f(2.4)), c/12.92, c<=vec3f(0.04045));
}
fn encode(c:vec3f) -> vec3f {
    return select(1.055*pow(max(c,vec3f(0.)),vec3f(1./2.4))-0.055, c*12.92, c<=vec3f(0.0031308));
}
fn sampleAt(uv:vec2f) -> vec3f {
    return textureSampleLevel(source,linearSampler,uv,0.).rgb;
}
fn videoAt(uv:vec2f) -> vec3f {
    return decode(textureSampleBaseClampToEdge(frame,linearSampler,uv).rgb);
}
fn blend(uv:vec2f,c:vec3f) -> vec4f {
    let old = textureSampleLevel(history,linearSampler,uv,0.).rgb;
    return vec4f(mix(old,c,params.light.x),1.);
}
fn spatial(uv: vec2f) -> vec3f {
    let d = params.map.xy * 0.25;
    let e = vec2f(d.x,-d.y);
    return 0.25*(videoAt(uv+d)+videoAt(uv-d)+videoAt(uv+e)+videoAt(uv-e));
}
@fragment fn video(v: Vertex) -> @location(0) vec4f {
    return blend(v.uv,spatial(v.uv));
}
struct Capture {
    @location(0) background: vec4f,
    @location(1) raw: vec4f,
}
@fragment fn videoShared(v: Vertex) -> Capture {
    let raw = spatial(v.uv);
    return Capture(blend(v.uv,raw),vec4f(raw,1.));
}
@fragment fn artwork(v: Vertex) -> @location(0) vec4f {
    return blend(v.uv,decode(sampleAt(v.uv)));
}
// One workgroup builds the RGB and luminance histograms. The reduction
// never leaves this command buffer. The first 48 bytes also feed lyric ink.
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
var<workgroup> sectors: array<atomic<u32>, 28>;
var<workgroup> sums: array<vec3f, 128>;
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
fn addPixel(pixel: vec3f) {
    let rgb = vec3u(round(255. * saturate(pixel)));
    let level = u32(round(dot(vec3f(rgb),vec3f(0.2126,0.7152,0.0722))));
    atomicAdd(&levels[level],1u);
    if params.timing.w < 0. { return; }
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
// Linear sRGB to OKLab. Only occupied bins pay for the perceptual transform.
fn lab(rgb: vec3f) -> vec3f {
    let lms = pow(vec3f(
        dot(rgb,vec3f(.41222147,.53633254,.05144599)),
        dot(rgb,vec3f(.21190350,.68069955,.10739696)),
        dot(rgb,vec3f(.08830246,.28171884,.62997870))),vec3f(1./3.));
    return vec3f(dot(lms,vec3f(.21045426,.79361779,-.00407205)),
        dot(lms,vec3f(1.97799850,-2.42859221,.45059371)),
        dot(lms,vec3f(.02590404,.78277177,-.80867577)));
}
fn fromLab(c: vec3f) -> vec3f {
    let v = c.x + vec3f(dot(c.yz,vec2f(.39633778,.21580376)),
        dot(c.yz,vec2f(-.10556135,-.06385417)),dot(c.yz,vec2f(-.08948418,-1.29148555)));
    let lms = v*v*v;
    return encode(saturate(vec3f(dot(lms,vec3f(4.07674166,-3.30771159,.23096993)),
        dot(lms,vec3f(-1.26843800,2.60975740,-.34131940)),
        dot(lms,vec3f(-.00419609,-.70341861,1.70761470)))));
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
    if params.timing.w >= 0. {
        var candidates: array<vec4f,4>;
        var groups: array<u32,4>;
        var sum = vec3f(0.);
        for (var k = 0u; k < 4u; k++) {
            let i = lane + k*128u;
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
        for (var step = 64u; step > 0u; step >>= 1u) {
            if lane < step { sums[lane] += sums[lane+step]; }
            workgroupBarrier();
        }
        let mean = sums[0]/params.grid.y;
        if lane == 0u {
            // Compare raw consecutive distributions, never the eased colors.
            var change = 0.;
            for (var h = 0u; h < 28u; h++) {
                let p = f32(atomicLoad(&sectors[h]))/params.grid.y;
                change += abs(result.distribution[h/4u][h%4u]-p);
                result.distribution[h/4u][h%4u] = p;
            }
            let shift = distance(mean,result.mean.xyz);
            cut = u32(params.palette.z > 0. && (shift > .18 || (change > 1.3 && shift > .06)));
            result.mean = vec4f(mean,1.);
            previous[0] = result.held[0].xyz;
            previous[1] = result.held[1].xyz;
        }
        workgroupBarrier();
        for (var k = 0u; k < 4u; k++) {
            let c = candidates[k];
            if c.w == 0. { continue; }
            let score = accent(c.xyz,u32(c.w),groups[k],mean);
            candidates[k].w = score;
            if score > 0. { atomicMax(&primary,rank(score,lane+k*128u,c.xyz,0u)); }
        }
        workgroupBarrier();
        let winner = select(atomicLoad(&primary),atomicLoad(&dominant),atomicLoad(&primary)==0u);
        let first = lab(decode(swatch(winner & 511u)));
        for (var k = 0u; k < 4u; k++) {
            let c = candidates[k];
            let score = c.w * distance(c.xyz,first);
            if score > 0. { atomicMax(&secondary,rank(score,lane+k*128u,c.xyz,1u)); }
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
    // The host supplies floor(0.9 * sample count).
    for (; level < 255u; level++) {
        count += atomicLoad(&levels[level]);
        if count > u32(params.grid.z) { break; }
    }
    let light = f32(level) / 255.;
    if params.timing.z >= 0. {
        let gain = min(1., (1. - 0.8 * params.timing.z) / max(0.001,light));
        if result.dim.w == 0. || gain != result.dim.y {
            result.dim = vec4f(gainAt(result.dim), gain, params.timing.x, 1.);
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
                rgb = fromLab(mix(lab(decode(result.colors[i].rgb)),fresh,weight));
            }
            let brightness = select(1., light, params.light.y > 0.);
            result.colors[i] = vec4f(rgb,mix(result.colors[i].a,brightness,weight));
        }
    }
}
fn gridUV(i: u32) -> vec2f {
    let w = u32(params.grid.x);
    return (vec2f(f32(i%w),f32(i/w)) + .5)*vec2f(params.grid.w,params.palette.x);
}
@compute @workgroup_size(128)
fn analyzeVideo(@builtin(local_invocation_index) lane:u32) {
    for (var i = lane; i < u32(params.grid.y); i += 128u) {
        let uv = gridUV(i);
        if params.palette.w > 0. {
            // Match the nearest raw-map texel even between background captures.
            addPixel(encode(spatial((floor(uv/params.map.xy)+.5)*params.map.xy)));
        } else {
            addPixel(textureSampleBaseClampToEdge(frame,linearSampler,uv).rgb);
        }
    }
    reduce(lane);
}
@compute @workgroup_size(128)
fn analyzeMap(@builtin(local_invocation_index) lane:u32) {
    for (var i = lane; i < u32(params.grid.y); i += 128u) {
        let uv = gridUV(i);
        if params.light.y > 0. {
            addPixel(encode(textureLoad(source,vec2i(uv*vec2f(textureDimensions(source))),0).rgb));
        } else {
            addPixel(encode(sampleAt(uv)));
        }
    }
    reduce(lane);
}
@fragment fn tint(v:Vertex) -> @location(0) vec4f {
    let c = encode(sampleAt(v.uv));
    let dark = 1. - smoothstep(0.,0.5,dot(c,vec3f(0.299,0.587,0.114)));
    return vec4f(mix(c,vec3f(0.157,0.157,0.235),dark*0.15),1.);
}
@fragment fn blur(v:Vertex) -> @location(0) vec4f {
    let d = vec2f(v.offset)/vec2f(textureDimensions(source));
    let e = vec2f(d.x,-d.y);
    return vec4f((sampleAt(v.uv+d)+sampleAt(v.uv-d)+sampleAt(v.uv+e)+sampleAt(v.uv-e))*0.25,1.);
}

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
@fragment fn output(v:Vertex) -> @location(0) vec4f {
    let uv = vec2f(v.uv.x,1.-v.uv.y);
    let t = params.motion.x*0.05;
    let center = uv-0.5;
    let weight = 1.-smoothstep(0.,0.7,length(center));
    let large = vec2f(noise(uv*0.35+vec2f(t,t*0.7)),noise(uv*0.35+vec2f(-t*0.8,t*0.5)+50.));
    let small = vec2f(noise(uv*0.9+vec2f(t*1.2,-t)+vec2f(100,0)),noise(uv*0.9+vec2f(-t,t*1.1)+vec2f(0,100)));
    let warped = uv+mix(large,small,0.35)*weight*params.motion.y;
    let c = sampleAt(vec2f(warped.x,1.-warped.y))*(1.-dot(center,center)*0.3);
    let gray = dot(c,vec3f(0.299,0.587,0.114));
    let p = fract(vec3f(floor(uv/params.map.zw),floor(params.motion.x*60.))*0.1031);
    let q = p+dot(p,p.zyx+31.32);
    let grain = (fract((q.x+q.y)*q.z)-0.5)*params.motion.w;
    let rgb = mix(vec3f(gray),c,params.motion.z)+grain;
    let dim = gainAt(lighting.dim);
    if params.light.w > 0.5 {
        let linear = decode(max(rgb,vec3f(0.))*dim);
        let gain = mix(1.,params.light.z,smoothstep(0.65,1.,gray));
        return vec4f(encode(min(vec3f(4.),linear*gain)),1.);
    }
    return vec4f(saturate(rgb)*dim,1.);
}
