---
"@braccato/core": patch
---

Reduce GPU work for glowing words and blurred lines during playback. Reuse stationary blurs as a glow shrinks and spend less CPU time preparing scroll positions between lines.
