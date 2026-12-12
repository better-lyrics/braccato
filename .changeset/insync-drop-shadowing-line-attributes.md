---
"@braccato/insync": patch
---

Stop writing a kept `<p>` attribute from another namespace that shares a local name with one Composer writes (`key`, `agent`, `begin`, `end`), such as lrc.red's `lrc:key`. It went stale as soon as lines moved, and readers that strip prefixes took it in place of the renumbered `itunes:key`, so translations and romanizations landed on the wrong lines. It is left out at write time, so projects that already kept it are fixed on their next export. Every other kept attribute is written as before.
