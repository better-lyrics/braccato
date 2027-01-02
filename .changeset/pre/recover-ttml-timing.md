---
"@braccato/parsers": patch
---

Prevent lyrics from jumping back and forth when a TTML line has invalid timestamps. Use the timing of its words when available and skip lines with no usable timing.
