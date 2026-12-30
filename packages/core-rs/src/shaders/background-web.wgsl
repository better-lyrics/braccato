@group(0) @binding(4) var frame: texture_external;
fn videoAt(uv:vec2f) -> vec3f {
    return decode(textureSampleBaseClampToEdge(frame,linearSampler,uv).rgb);
}
// One pixel, unfiltered. Filtering often needs a second cache line.
fn pixelAt(uv:vec2f) -> vec3f {
    return decode(textureLoad(frame,vec2u(uv*vec2f(textureDimensions(frame)))).rgb);
}
