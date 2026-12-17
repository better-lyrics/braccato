---
"@braccato/core": patch
---

Use a quarter of the glyph texture memory at static and exact font weights. Reuse repeated glyph outlines during weight changes and combine small text glows into one GPU pass. On SDR displays, draw ordinary text and cached blurs with a simpler shader and skip glows below 8-bit precision. Interpolated weights keep all three samples.
