---
"@braccato/core": patch
---

- Letters that a theme turns or skews are no longer drawn upright.
- Lyrics stay sharp at every panel height with display scales such as 125% and 150%.
- A line far from view no longer stays blank after a seek.
- A word moved with `setStart` gets new timings for its letters.
- A word with a malformed duration, such as `end="indefinite"` in TTML, no longer stops the renderer.
- A paused or stopped animated cover shows its last frame in the background and the lyric colors.
