---
"@braccato/core": patch
---

Draw lyrics with WebGL2 in Picture-in-Picture windows and iframes, where they stayed blank. If a graphics backend does not start within ten seconds, the renderer now moves on to WebGL2 or reports `braccato:error`. When a song's fonts take longer than a second, its lyrics show in the fonts already loaded, or as plain text, until they arrive.
