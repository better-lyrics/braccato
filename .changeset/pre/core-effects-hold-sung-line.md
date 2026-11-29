---
"@braccato/core": patch
---

A line keeps the sung line's distance effects while it is still sung, until its words end or the next line starts, whichever is later. The effects followed the autoscroll, which runs `--blyrics-scroll-timing-offset` ahead of the audio, so a theme that hides sung lines with `--blyrics-line-opacity-before: 1 0` hid the last half second of every line while it was still being sung. The scroll and the lines still to come keep their timing, and once the line is over it eases to its `-before` values over the active line's glide.
