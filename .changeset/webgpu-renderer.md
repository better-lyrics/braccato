---
"@braccato/core": minor
---

The lyrics renderer prefers WebGPU and falls back to WebGL2 when WebGPU is unavailable or cannot recover. Read `renderer.backend` or listen for `braccato:backend` on the mount. If neither backend works, the mount emits `braccato:error` with phase `gpu`. GPU profiles now include mip passes in the main submission.
