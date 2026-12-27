---
"@braccato/core": patch
---

Reuse text layout when updating translations or retiming lyrics, reduce temporary allocations when painting timed words, and skip redundant GPU uploads during playback. WebGL now updates the active part of the lyric data texture. Clock updates also avoid serializing unchanged settings.
