---
"@braccato/core": patch
---

Reduce CPU and GPU use during lyric playback. Reuse shaping and variable font outlines, update only changed glyphs and canvas regions, batch WebGPU commands, and keep settled lyrics on screen between changes. Speed up translation lookups on long songs.
