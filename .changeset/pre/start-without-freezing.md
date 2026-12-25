---
"@braccato/core": patch
---

Starting lyrics or a background no longer freezes the page and the other canvases on it while the graphics driver compiles shaders. They are compiled in the background, and the first lyrics appear sooner.

Lyrics play with WebGPU in Firefox. The background can't, because Firefox has no way to read video there, and `createBackground` now says so at once.
