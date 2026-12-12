---
"@braccato/parsers": patch
---

Read a TTML line's key, singer and times only from their own attributes. With namespace prefixes stripped, an attribute from another namespace with the same local name, such as lrc.red's `lrc:key` written after `itunes:key`, replaced the line's own, so the line took another line's translation and romanization. Such attributes are now ignored: `key` is read only unprefixed or from the iTunes namespace, `agent` only unprefixed or from the TTML metadata namespace, and `begin` and `end` only unprefixed.
