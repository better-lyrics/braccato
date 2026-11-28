---
"@braccato/core": patch
---

Autoscroll reads the theme's line-scroll settings again, as `@braccato/core` 1.x did. These are `blyrics-line-scroll-duration` and its `-above-`, `-active-` and `-below-` versions, `blyrics-line-scroll-timing-function`, and `blyrics-line-scroll-start-easing` and its side versions. A theme can change how long each line's glide takes and how it eases, or give every side one duration so the lines move together instead of spreading apart. Until now the renderer ignored these settings and always used the default timings. A theme's distance effects, such as blurring the lines still to come, now move with the sung line's glide, over its duration and with its easing. Before, they took a fixed 750ms, a little shorter than the default glide.
