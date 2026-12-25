---
"@braccato/core": minor
"@braccato/theme-compiler": patch
---

The animated background is painted 30 times a second by default, instead of on every refresh. Themes with fewer than 8 rounds of blur or a speed above 1 keep the display's rate, because the steps would show there. Set `backgroundFrameRate`, or `framerate` in a theme's `background` block, for another rate. Zero follows the display.

The background also blurs in fewer passes, and it keeps the small map of each frame of an animated cover, so the browser has to copy each frame for it only once. The maps take up to 64 MB of GPU memory.
