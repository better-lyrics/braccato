---
"@braccato/insync": patch
---

Read a line key from any namespace as the line's one key, and never keep or write a second one. lrc.red writes `lrc:key` beside `itunes:key`; it was kept and written back after the renumbered `itunes:key`, went stale as soon as lines moved, and readers that strip prefixes took it instead, so translations and romanizations landed on the wrong lines. A file with only `lrc:key` now maps its translations by it, and projects that already kept one drop it on their next export.
