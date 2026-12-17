---
"@braccato/core": patch
---

Reduce WebGPU work during playback by reusing glyph outlines and unchanged blur regions. Native exact-weight animations now refresh just the affected clusters when they fit in the line texture.
