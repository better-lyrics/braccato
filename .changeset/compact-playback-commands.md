---
"@braccato/core": patch
---

Reduce CPU time during playback by sending small text glow updates and their canvas draw to WebGPU together. Text and animations still update at the display refresh rate.
