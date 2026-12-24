// See paint::mix. Decode at vertices so even an animated gradient on a
// large glyph only needs four lookups. Brightness lives in primary.a.
fn ink_color(c: vec4f) -> vec4f {
    if c.r >= 0. || c.a <= 0. { return c; }
    let tag = -c.r / c.a;
    let dim = select(1., palette[0].a, tag >= 7.5);
    if tag >= 7.5 && tag < 32. {
        return vec4f(tag - 8., c.gb / c.a, 1.) * (dim * c.a);
    }
    let slot = u32(round(tag)) % 32u;
    var rgb = palette[min(slot, 3u) - 1u].rgb;
    if c.b > 0. {
        let packed = round(c.g / c.a);
        let code = u32(max(0., packed));
        var other = vec3f(f32(code >> 14u), f32((code >> 7u) & 127u), f32(code & 127u)) / 127.;
        if packed < 0. { other = palette[u32(-packed) - 1u].rgb; }
        rgb = mix(rgb, other, c.b / c.a);
    }
    return vec4f(rgb, 1.) * (dim * c.a);
}
