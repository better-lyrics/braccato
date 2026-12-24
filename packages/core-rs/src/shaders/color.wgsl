fn decode(c:vec3f) -> vec3f {
    return select(pow((max(c,vec3f(0.))+0.055)/1.055,vec3f(2.4)), c/12.92, c<=vec3f(0.04045));
}
fn encode(c:vec3f) -> vec3f {
    return select(1.055*pow(max(c,vec3f(0.)),vec3f(1./2.4))-0.055, c*12.92, c<=vec3f(0.0031308));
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
    return encode(max(vec3f(0.),vec3f(dot(lms,vec3f(4.07674166,-3.30771159,.23096993)),
        dot(lms,vec3f(-1.26843800,2.60975740,-.34131940)),
        dot(lms,vec3f(-.00419609,-.70341861,1.70761470)))));
}
fn polar(c: vec3f) -> vec3f {
    let chroma = length(c.yz);
    var hue = 0.;
    if chroma > 0.000001 {
        hue = degrees(atan2(c.z, c.y));
        if hue < 0. { hue += 360.; }
    }
    return vec3f(c.x, chroma, hue);
}
fn cartesian(c: vec3f) -> vec3f {
    let h = radians(c.z);
    return vec3f(c.x, c.y * cos(h), c.y * sin(h));
}
