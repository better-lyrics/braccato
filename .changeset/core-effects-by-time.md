---
"@braccato/core": minor
---

The distance effects can follow each line's own timing instead of the scroll. Give a list a step that is a time, such as `1s`, and it counts in that much song time: an `-after` list by the time until a line starts, a `-before` list by the time since the line stopped being sung. A line ahead then eases into the sung line's look as its start nears, rather than taking it the moment autoscroll reaches for it. Each list takes the first step set out of its own (`--blyrics-line-blur-after-step`), its effect's (`--blyrics-line-blur-step`) and every list's (`--blyrics-line-effects-step`), and `none` counts lines, so one theme can fade by line and blur by time. Without a step the lists count lines, as before.

A new `--blyrics-line-scale` list, with `-before` and `-after` versions, sets the scale a line rests at while it is not sung, in place of `--blyrics-scale`, by lines or by time in the same way. The sung line still grows to `--blyrics-active-scale`.
