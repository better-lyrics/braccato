// Linear history, with encoded sRGB at the browser inputs and both canvas outputs.
// Locations 0..4 are populated only for resources the chosen entry uses.
struct Params {
    motion: vec4f, // time, warp, saturation, dither
    light: vec4f,  // temporal blend, dimming, HDR highlight gain, HDR enabled
    tint: vec4f,
    map: vec4f,    // inverse map size, inverse canvas size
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
@fragment fn video(v: Vertex) -> @location(0) vec4f {
    let d = params.map.xy * 0.25;
    let e = vec2f(d.x,-d.y);
    return blend(v.uv,0.25*(videoAt(v.uv+d)+videoAt(v.uv-d)+videoAt(v.uv+e)+videoAt(v.uv-e)));
}
@fragment fn artwork(v: Vertex) -> @location(0) vec4f {
    return blend(v.uv,decode(sampleAt(v.uv)));
}
@fragment fn analyze(v:Vertex) -> @location(0) vec4f {
    return vec4f(encode(sampleAt(v.uv)),1.);
}
@fragment fn tint(v:Vertex) -> @location(0) vec4f {
    let c = encode(sampleAt(v.uv));
    let dark = 1. - smoothstep(0.,0.5,dot(c,vec3f(0.299,0.587,0.114)));
    return vec4f(mix(c,params.tint.rgb,dark*params.tint.a),1.);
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
    if params.light.w > 0.5 {
        let linear = decode(max(rgb,vec3f(0.))*params.light.y);
        let gain = mix(1.,params.light.z,smoothstep(0.65,1.,gray));
        return vec4f(encode(min(vec3f(4.),linear*gain)),1.);
    }
    return vec4f(saturate(rgb)*params.light.y,1.);
}
