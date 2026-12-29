---
"@braccato/core": minor
"@braccato/theme-compiler": minor
---

Prepare the next song's lyrics during idle time with `view.prepareLyrics`. The current song keeps playing while the renderer decodes the next song and shapes its text. Pass `slide: true` to `setLyrics` to let the last visible words finish animating as the next song slides into view. In `@lyrics`, use `scroll { song-switch { duration: 940ms; easing: linear; } }` to customize that slide independently of line scrolling.
