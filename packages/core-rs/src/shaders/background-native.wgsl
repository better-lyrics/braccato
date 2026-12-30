// The host provides a decoded, filterable RGBA or BGRA texture, with sRGB
// values in an unorm view. Only the web adapter uses texture_external.
@group(0) @binding(4) var frame: texture_2d<f32>;
fn videoAt(uv:vec2f) -> vec3f {
    return decode(textureSampleLevel(frame,linearSampler,uv,0.).rgb);
}
fn pixelAt(uv:vec2f) -> vec3f {
    return decode(textureLoad(frame,vec2u(uv*vec2f(textureDimensions(frame))),0).rgb);
}
