---
"@braccato/core": patch
---

Draw lyrics with WebGL2 in Picture-in-Picture windows and iframes, where they stayed blank. If a graphics backend does not start within ten seconds, the renderer now moves on to WebGL2 or reports `braccato:error`. Font downloads are retried, and a theme font that is slow, damaged or missing leaves lyrics in the catalog's own font. The unstyled transcript now shows only when no font can draw the song after those retries or ten seconds.
