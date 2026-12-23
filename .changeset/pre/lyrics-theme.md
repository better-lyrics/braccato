---
"@braccato/theme-compiler": minor
"@braccato/core": patch
---

Compile Better Lyrics `@lyrics` blocks and get diagnostics, hover help and completions in browsers and Node.js using the same WebAssembly compiler.

The renderer and compiler now share value parsing so themes use the same colors, timing and arithmetic in the editor and during playback.

Bare times default to milliseconds. Use the editor fixes or migrate old seconds settings, for example `early-seconds: 0.67` becomes `early: 670ms`. In animation shorthand, put a delay before the repeat count, for example `lift 320ms 0ms 2`. Transforms resolve `rem` against the host root font size.
