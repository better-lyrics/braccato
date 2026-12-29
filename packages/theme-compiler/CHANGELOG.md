# @braccato/theme-compiler

## 0.1.0-beta.8

### Patch Changes

- 6b17f02: The example value for `beat-zoom` is 2.5, the new default for artwork.

## 0.1.0-beta.7

### Minor Changes

- 6fce60e: Prepare the next song's lyrics during idle time with `view.prepareLyrics`. The current song keeps playing while the renderer decodes the next song and shapes its text. Pass `slide: true` to `setLyrics` to let the last visible words finish animating as the next song slides into view. In `@lyrics`, use `scroll { song-switch { duration: 940ms; easing: linear; } }` to customize that slide independently of line scrolling.

## 0.1.0-beta.6

### Patch Changes

- 5df1ec0: Let a host supply a beat signal to animate background speed and zoom. Themes can tune artwork and video separately and opt into backgrounds on browse pages. Hosts can draw the animated background in SDR with WebGL2 when WebGPU is unavailable.

## 0.1.0-beta.5

### Patch Changes

- 4390dcb: The animated background is painted 30 times a second by default, instead of on every refresh. Themes with fewer than 8 rounds of blur or a speed above 1 keep the display's rate, because the steps would show there. Set `backgroundFrameRate`, or `framerate` in a theme's `background` block, for another rate. Zero follows the display.
  
  The background also blurs in fewer passes, and it keeps the small map of each frame of an animated cover, so the browser has to copy each frame for it only once. The maps take up to 64 MB of GPU memory.

## 0.1.0-beta.4

### Minor Changes

- 062607c: The theme compiler accepts album and video palette tokens and suggests them in the editor. Themes can follow video colors and brightness without rebuilding lyrics. The optional background renderer shares a WebGPU device with lyrics while keeping its own refresh rate, resolution and display range. The background checks for completion less often and stops requesting frames when its queue is full. Hidden documents suspend rendering independently of visible Picture-in-Picture windows. Themes can set independent smoothing and frame rates for video backgrounds and lyric colors. WebGPU computes palettes, brightness and auto-dimming on the device, including when the host only requests lyric colors. Views without a shared GPU palette keep their theme fallback colors. The palette reuses the downsampled video before background smoothing. Perceptual accent selection, a stability margin and scene-cut detection keep lyric colors steady through small changes and responsive to cuts.
  
  Relative video colors support sRGB, linear sRGB, OKLab and OKLCH with extended highlights on HDR displays. Artwork and video backgrounds now default to full opacity and 50% brightness. Themes can adjust brightness independently of opacity. Pausing playback also stops animated artwork. HDR lyrics redraw only the moving rows during localized changes. Overlapping lines and the background can update together in one GPU submission. Still artwork shares the lyric command encoder. Backgrounds compute their warp on a grid and accept an optional frame rate for artwork and video without limiting lyric colors.

## 0.1.0-beta.3

### Minor Changes

- 31cddfb: Fade the highlight into the sung color over time without changing the sweep timing. The tint halves every 200 ms by default. Adjust it with `edge-trail-half-life`. Backing vocals and timed transliterations now follow their own sweeps, and untimed transliterations inherit the active word color while their line is sung. The instrumental note fills with the same color as sung words.

## 0.1.0-beta.2

### Minor Changes

- 85e46e9: Use extended sRGB colors for HDR and set `edge-color` inside `word highlight` to tint the moving edge independently. This replaces the beta `hdr-gain` properties. For example, use `color(srgb-linear 1.5 1.5 1.5)` for white at 1.5× reference brightness, or use `color(from album.primary srgb-linear calc(r * 1.5) calc(g * 1.5) calc(b * 1.5))` to brighten the album color. Headless renders with `--hdr` also select HDR rules.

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
