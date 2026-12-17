---
"@braccato/core": patch
---

Speed up small text glows by sharing glyph coverage tests and blur samples between neighboring pixels. Avoid temporary JavaScript arrays when uploading frame data to WebGPU.
