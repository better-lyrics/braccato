---
"@braccato/core": patch
---

Native lyrics now rasterize glyph outlines on WebGL2 by default. The renderer falls back to CPU masks when the glyph shader is unavailable. The optional WebGPU build also supports GPU rasterization and builds smaller texture levels only when a blur needs them.
