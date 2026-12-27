# @braccato/rics

## 0.2.0-beta.1

### Patch Changes

- 8dd09f6: RICS now reuses the compiler's error list on successful builds. Compilation errors and timeouts still return the original source.

## 0.2.0-beta.0

### Minor Changes

- 115c3f3: Rust now shapes, wraps and animates lyrics across scrolling, Stage and picture-in-picture views. Themes can animate individual letters and syllables using TTML vocal cues. The wgpu renderer reuses unchanged glyphs and blurs. Across four playback benchmarks with the updated Better Lyrics host in Chrome on Intel Gen 9, CPU time per refresh fell 32–56% and GPU time per draw fell 57–69%.
  
  The renderer loads the WebGL2 fallback only when WebGPU is unavailable or cannot recover after device loss. Loading line-break dictionaries on demand reduced the gzipped WebGPU Wasm from 3.47 MB to 1.28 MB. Themes with many CSS comments no longer stall font discovery.
  
  **Migrating web hosts**
  
  - Supply a font catalog to `load` or pass font bytes to `setFonts`. Web builds no longer bundle a font. `setFonts([])` waits for fonts and falls back to the accessible transcript.
  - Ship `pkg/dictionaries/` and `pkg/webgl/`. If you move them, set `dictionaryUrl` in the font options and pass the absolute URL of `braccato_gl.js` as the third argument to `load` or `loadSync`.
  - Listen for `braccato:backend` on the mount and read `event.detail.backend` (`webgpu` or `webgl2`). A switch replaces the canvas and renderer, so read `view.renderer.backend` from the current view. A `braccato:error` with phase `gpu` means neither backend is available.

## 0.1.3

### Patch Changes

- e502963: Add a `bugs` field to the package manifest so npm links to the issue tracker.
