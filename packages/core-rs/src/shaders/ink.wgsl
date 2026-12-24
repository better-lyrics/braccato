// The first three slots refer directly to the shared palette. A theme can
// specialize slots 4–9 for line colors, glows, sung text and the sweep edge.
fn swatch_ink(slot: u32) -> vec4f {
    // relative video
    return vec4f(palette[clamp(slot, 1u, 3u) - 1u].rgb, 1.);
}

// See paint::mix. Resolve the straight color before coverage, including
// relative alpha. The palette's own alpha stores brightness, not opacity.
fn ink_color(c: vec4f) -> vec4f {
    if c.r >= 0. || c.a <= 0. { return c; }
    let tag = -c.r / c.a;
    let dim = select(1., palette[0].a, tag >= 15.5);
    if tag >= 15.5 && tag < 32. {
        return vec4f(tag - 16., c.gb / c.a, 1.) * (dim * c.a);
    }
    var color = swatch_ink(u32(round(tag)) % 32u);
    if c.b > 0. {
        let packed = round(c.g / c.a);
        let code = u32(max(0., packed));
        let ceiling = select(1., 1.8247963, code >= 2097152u);
        var other = vec4f(vec3f(f32((code >> 14u) & 127u), f32((code >> 7u) & 127u), f32(code & 127u)) * (ceiling / 127.), 1.);
        if packed < 0. { other = swatch_ink(u32(-packed)); }
        color = mix(color, other, c.b / c.a);
    }
    return vec4f(color.rgb, 1.) * (color.a * dim * c.a);
}
