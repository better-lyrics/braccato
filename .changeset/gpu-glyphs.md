---
"@braccato/core": patch
---

Native lyrics now rasterize glyph outlines on the GPU by default. Mixed content and oversized outlines can still use CPU masks. The renderer builds smaller texture levels only when a blur needs them.
