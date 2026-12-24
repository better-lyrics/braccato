# @braccato/theme-compiler

## 0.1.0-beta.1

### Patch Changes

- f587a70: Use the canonical Git repository URL in the theme compiler’s npm metadata.

## 0.1.0-beta.0

### Minor Changes

- cb13ea7: Compile Better Lyrics `@lyrics` blocks and get diagnostics, hover help and completions in browsers and Node.js using the same WebAssembly compiler.
  
  The renderer and compiler now share value parsing so themes use the same colors, timing and arithmetic in the editor and during playback.
  
  Bare times default to milliseconds. Use the editor fixes or migrate old seconds settings, for example `early-seconds: 0.67` becomes `early: 670ms`. In animation shorthand, put a delay before the repeat count, for example `lift 320ms 0ms 2`. Transforms resolve `rem` against the host root font size.

### Patch Changes

- cb13ea7: Highlight the failing token in lyric values and suggest corrections for misspelled inputs, units, colors and easing names. Validate easing curves and gradient stops using the renderer's shared parser.
