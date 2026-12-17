---
"@braccato/core": patch
---

Use a quarter of the glyph texture memory at static and exact font weights. Reuse repeated glyph outlines during weight changes and combine small text glows into one GPU pass. Interpolated weights keep all three samples.
