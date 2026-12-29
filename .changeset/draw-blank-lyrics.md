---
"@braccato/core": patch
---

Draw lyrics with WebGL2 in Picture-in-Picture windows and iframes, where they stayed blank. If a graphics backend does not start within ten seconds, the renderer now moves on to WebGL2 or reports `braccato:error`. Failed font downloads are retried, and lyrics keep their styling meanwhile: a theme or translation font that is slow, damaged or missing no longer hides them, and characters without a font use system glyphs. The unstyled transcript now shows only when no font loads at all.
