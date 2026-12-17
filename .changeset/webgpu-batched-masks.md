---
"@braccato/core": minor
---

The lyrics renderer now requires WebGPU in a secure context. If the browser cannot provide a device, the mount emits `braccato:error` with phase `gpu`. Native text batches changing glyph masks with the final draw to reduce submission overhead during exact weight animations. GPU profiles now include mask and mip passes in the main submission.
