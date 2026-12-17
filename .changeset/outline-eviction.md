---
"@braccato/core": patch
---

Reduce frame time spikes when variable font weights animate. The renderer now evicts cached glyph outlines in smaller batches and keeps frequently used outlines within the same memory budget.
