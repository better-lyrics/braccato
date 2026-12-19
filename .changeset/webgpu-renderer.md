---
"@braccato/core": minor
---

The lyrics renderer now requires WebGPU in a secure context. If the browser cannot provide a device, the mount emits `braccato:error` with phase `gpu`. GPU profiles now include mip passes in the main submission.
