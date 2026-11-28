---
"@braccato/core": minor
---

Themes get a few more built-in looks for what they did with `.blyrics--active` and keyframes:

- **Line box:** `--blyrics-line-active-bg-color` and `--blyrics-line-active-border-color` are what a line's box eases to while it is sung. The hovered look still wins while the pointer is on the line.
- **Translations and romanizations:** `--blyrics-translated-active-color` and `--blyrics-romanized-active-color` are what they ease to while their line is sung. The romanization's falls back to the translation's.
- **Instrumental icon:** `--blyrics-instrumental-pulse-opacity` makes the icon breathe in opacity with its pulse, and `--blyrics-instrumental-idle-opacity` dims or hides it while its break is not playing.

All of them are unset by default, which keeps today's look. The note's fill also fades in as its break starts again, over `--blyrics-instrumental-fill-fade-duration` (150ms) with `--blyrics-instrumental-fill-fade-easing`, as it did in `@braccato/core` 1.x.
