# Expressive lyrics

The normal package ships a small immediate renderer and a separate native text module. Both use direct WebGL2. The host controls the font catalog. There is no implicit network access to a font service.

## Automatic native layout

Call `load()` as usual. Prepare native text alongside the first lyrics lookup. Await preparation before creating a view when native layout is required from the first song. To prioritize an immediate first draw, let preparation finish in the background.

```js
import { load } from "@braccato/core";
import { enableNativeText } from "@braccato/core/native";

await Promise.all([
  load(),
  enableNativeText({
    fonts: [
      { url: "/fonts/Primary.woff2" },
      { url: "/fonts/Arabic.woff2", match: /\p{Script=Arabic}/u },
      { url: "/fonts/Hebrew.woff2", match: /\p{Script=Hebrew}/u },
    ],
    exclude: /\p{Emoji_Presentation}/u,
    onError: console.warn,
  }).catch(console.warn),
]);
```

For the host catalog, use trusted, fixed URLs. The optional `wasm` argument accepts the same sources as `load`. Bundlers can resolve the native bytes through `@braccato/core/native/wasm`. The small entry does not import this binary. Each catalog has up to 32 faces. An unmatched face with no `match` pattern loads during preparation. All other faces load on demand from actual text, including late translations. Use stateless regular expressions. One catalog shares pending requests and decoded bytes across views. Individual files are limited to 16 MiB and a renderer accepts up to 64 MiB of decoded font data. Keep catalogs small.

Once ready, native text is the default for newly created views. If the first song beats compilation, the adapter switches at the next song boundary. Use a stable `songKey` for in-place provider updates. A custom element already created with the small renderer keeps it until reconnection. Within a native-capable view, late subsets upgrade existing line shells in place. Failed requests, missing glyphs, excluded scripts and themes declaring an unsupported custom font use browser layout. Set `fonts: []` explicitly to keep browser text.

Better Lyrics starts preparation on the first song with metadata. It uses packaged Satoshi and local Noto variable subsets for Arabic, Hebrew, Devanagari, Thai, Cyrillic, Greek, Vietnamese and extended Latin. CJK, emoji and unsupported text keep browser fallback. The Firefox page-world bridge and options preview use the small module. Builds with the older published renderer continue using the browser path until the package pin changes.

The automatic module includes ICU’s Thai segmentation dictionary. Han, Hiragana, Katakana, Khmer, Lao and Myanmar text in lyrics or decorations selects browser layout, even if a custom catalog supplies the font. The dedicated native and WebGPU builds enable `full-dictionaries` for hosts that supply their own fonts and need native layout for those scripts. Both configurations retain bidirectional paragraph processing and shaping.

### Named fonts

Give a catalog entry a `family` to reserve it for themes using that typeface. For example, `{ url: "/fonts/rounded.woff2", family: "Rounded" }` is loaded for `.blyrics-container { --blyrics-font-family: "Rounded", sans-serif; }`. Use a single literal primary family in that declaration. Other family overrides and font shorthands in the theme select browser layout. A named face can also have a script matcher. Keep a CSS `@font-face` available for fallback. Named catalog entries take precedence over web fonts.

### Web fonts in themes

To let native text use fonts specified in theme CSS, pass the following option to `enableNativeText`. Omit it to leave all remote font handling to browser CSS.

```js
themeFonts: {
  fontOrigins: ["https://fonts.gstatic.com"],
  stylesheetOrigins: ["https://fonts.googleapis.com"],
}
```

Set a single literal primary family with `--blyrics-font-family`. Use a normal upright `@font-face` with an absolute HTTPS URL first in `src`, or a top-level unconditional `@import` from an approved stylesheet origin. The native loader matches the closest weight and selects Unicode ranges from the song and its decorations. It requests only URLs present in the stylesheet. It never adds lyric text to a URL. Browser layout remains available during loading and on failure.

These lists only control the native loader. The original CSS still applies under the document's own policies. Native requests require CORS and omit credentials and referrers. Redirects and nested imports are unsupported. Limits are two stylesheets of 256 KiB each, four matching files of 4 MiB each, 8 MiB per expanded WOFF2 and eight seconds per request. WOFF2, TTF and OTF files must pass browser font validation. Pending loads and decoded fonts are shared across views in the same catalog.

## Explicit builds and fonts

| Command from the repo root | Layout | Graphics |
| --- | --- | --- |
| `pnpm -C packages/core-rs build` | Browser plus a separately loadable Rust module | WebGL2 with GPU glyph masks for native text |
| `pnpm -C packages/core-rs build:native` (alias `build:webgl-raster`) | Rust when supplied fonts cover the song | WebGL2 with GPU glyph masks |
| `pnpm -C packages/core-rs build:cpu-raster` | Same font policy | WebGL2 with CPU glyph masks |
| `pnpm -C packages/core-rs build:webgpu` | Same font policy | wgpu with its browser WebGPU backend and CPU glyph masks |
| `pnpm -C packages/core-rs build:gpu-raster` | Same font policy | Experimental WebGPU outline rasterization |

Run the workspace build before building a variant. Running it again restores the two-module package. The following example uses a dedicated native build or a prepared native module. Supply trusted TTF or OTF files as ordered byte arrays, up to 64 MiB in total. No fonts ship with the renderer. The experimental WebGPU build needs WebGPU and reports initialization failures via `braccato:error` with phase `gpu`. A host supporting both APIs should choose its bundle before creating the renderer.

```js
const view = document.querySelector("braccato-lyrics");
view.fonts = await Promise.all(["/Variable.ttf", "/Arabic.ttf"].map(async url => {
  const response = await fetch(url);
  if (!response.ok) throw new Error("Could not load " + url);
  return new Uint8Array(await response.arrayBuffer());
}));
view.lyrics = lyrics;
```

The renderer adapter accepts the same `fonts` option. A connected element's raw renderer accepts `setFonts(files)` in a native build. Empty arrays restore browser layout. Check `view.renderer.stats().nativeText` after the first layout. A missing glyph returns the song to browser layout. The next song retries the supplied fonts. Use outline fonts. Color bitmap emoji, arbitrary CSS effects on individual spans and exact browser font matching still need the browser path.

## Theme keyframes

Set the following CSS through the element's `theme` or the adapter's `setTheme`. Use top-level keyframes. The browser parses CSS on theme changes. Rust samples the resulting property tracks at the current media time, including after a backwards seek.

```css
.blyrics-container {
  --blyrics-word-animation: float;
  --blyrics-syllable-animation: swell expression(intensity);
  --blyrics-letter-animation: glint 320ms 0ms stagger(22ms);
}

@keyframes float {
  0%  { transform: translateY(0); animation-timing-function: ease-out; }
  35% { transform: translateY(-0.08em); }
  75% { transform: translateY(-0.025em); }
}
@keyframes swell {
  from { font-weight: 500; }
  to   { font-weight: 850; --blyrics-glow-multiplier: 1.35; }
}
@keyframes glint {
  20% { opacity: 0.82; }
  60% { transform: scale(1.04); }
}
```

- The targets are `line`, `word` (a joined group of timed spans), `syllable` (one timed part) and `letter` (a safe shaped cluster or browser grapheme). Joined scripts keep word-level motion.
- A reference takes a name, optional duration and delay in seconds or milliseconds, `stagger(time)`, repeat count from 1 to 256 and `alternate`. Without a duration, one cycle lasts as long as the target. A comma separates up to 16 clips per target. They run during the active line. The built-in motions still apply.
- Each property has its own stops. Use translation in px or em, scale, opacity, numeric font weight or the glow multiplier. Per-stop timing accepts the existing CSS easing functions including cubic Béziers and linear stop lists. Missing endpoints rest at identity or the base weight. Stops default to linear interpolation. Prefer explicit values over CSS variables inside keyframes.
- `expression(intensity)` replaces the time fraction with a cue value. It needs a timed part. A missing cue leaves the clip at rest. `--blyrics-expression-strength` scales the built-in interpretation from 0 to 2, with 1 as default. Zero disables authored input. Reduced motion disables custom clips and cues.
- `compileRics(source, { animations: { word: [{ name: "float" }] } })` produces the same binding. Ordinary RICS can include the declarations directly. The companion `create-bl-theme migrate` command adds bindings for simple legacy rules, preserves CSS and flags ambiguous cases.

### Combined theme inputs

The Better Lyrics compiler can put a `formula(…)` in a clip list or a line effect. For example, `word { scale-x: 1 + word.progress * line.progress; }` produces `--blyrics-word-animation: formula(scale-x number 1 word.progress line.progress mul add)`. The renderer validates the property, unit, operations and stack depth on theme load. It samples the expression from the current clocks without allocating a grid of keyframes.

Timing inputs include distance from focus and progress through the line, word and timed part. Frame inputs cover playback position in seconds, playback rate, viewport size in CSS pixels and each line’s scroll velocity in CSS pixels per second. Velocity samples the line’s current glide, with positive values for upward motion. Word and syllable formulas can supply a base glow radius in pixels before glow easing and multipliers.

Each clock exposes signed elapsed time and duration in milliseconds. Letters also have a logical index and count both within their timed part and across the whole word, a visual position from −1 to 1 within the word, and the start, end, duration, elapsed time and progress of their nominal highlight. The highlight window follows the leading and trailing edges of the swipe in reading order. Intensity, emphasis, stretch and signed pitch default to zero in combined formulas. On a line they come from the first active main part with expression data. A focus formula interpolates the nearest two distance stops using the same step and easing as a list. Reduced motion disables runtime formulas.

A compiled keyframe binding can include `formula(animation-timeline number …)` and `formula(when number …)`. The timeline samples the stops directly at a fraction clamped to 0–1 while the line is live. It can anticipate a note or hold a pose after the note ends. A zero or invalid condition skips only that clip. Both programs use the same bounded evaluator as property formulas.

### Word pulses and line focus

For a pulse that can outlast a word, set the following properties on the lyrics container. All weight and width effects here are opt-in and turn off with reduced motion.

```css
.blyrics-container {
  --blyrics-font-weight: 500;
  --blyrics-font-weight-stages: exact;
  --blyrics-line-weight: 500 440 300 210;
  --blyrics-line-scale-x: 1 0.96 0.78 0.72;
  --blyrics-word-pulse-scope: letter;
  --blyrics-word-pulse-start: 0%;
  --blyrics-word-pulse-attack: 180ms;
  --blyrics-word-pulse-attack-easing: ease-in-out;
  --blyrics-word-pulse-weight: 400;
  --blyrics-word-pulse-width: 0.125;
  --blyrics-word-pulse-hold: 140ms;
  --blyrics-word-pulse-settle: 680ms;
  --blyrics-word-pulse-settle-easing: ease-in-out;
  --blyrics-backing-color: #ecc280;
}
```

The two line lists share the distance, side, step and easing controls of `--blyrics-line-opacity`. Width scales around the alignment edge or center. The default `word` scope uses the first and last timed spans of a word. In `letter` scope each shaped cluster uses its fraction of the timed part, in reading order. Connected scripts keep one weight across the word. Start is a fraction of the cue duration. Short letters get the full attack duration, so neighbouring pulses can overlap. Word scope caps the attack at the remaining cue duration. The hold (default 0ms) starts once both the attack and the cue have finished. Attack and settle accept separate CSS easing functions. The defaults are `ease-out` for the attack and a quadratic ease-out for the return to rest. Weight adds to the current weight and clamps to the sampled range of 100–900. A width of `0.05` expands each non-joining part by 5% and shifts its neighbours. Wrapping stays fixed. Letter scope shifts neighbours in visual order and compresses only rows that would overflow. Allow room for expansion when using word scope. Browser layout samples alternate weights on its staging canvas. Use a variable face for the smoothest result.

### Font weight quality

Set `--blyrics-font-weight-stages` on `.blyrics-container`. This setting applies to animated weight from line effects, keyframes, timed pulses and expression cues. Use a variable font with a weight axis.

- `3` is the default. It caches the light, resting and heavy outlines and blends the nearest two.
- Integers from `3` through `17` select the total sample count. The resting weight stays on the grid. With a resting weight of 500, `9` samples every 100 units from 100 through 900. More samples reduce visible doubling at intermediate weights and use more texture space.
- `exact` disables weight blending. The renderer draws the requested outlines directly and refreshes the line texture when its weights change. This costs more during playback, especially with browser layout. `none` and `0` are aliases. Other unsupported settings fall back to `3`.

All modes keep the original shaping, line breaks and timing. Width pulses still shift neighbours within a row. Changing the stage count does not change the duration or easing of an animation.

## Authoring TTML

The experimental v1 namespace carries performance cues. It contains no CSS, shaders or executable code. Prefix spelling is arbitrary. Composer's timeline offers **Vocal expression** on a single timed syllable. Choose Swell, Stretch, Accent or Pitch rise. Cues on different channels combine. Clear expression removes all four from that span. Use TTML for custom curves.

```xml
<tt xmlns="http://www.w3.org/ns/ttml" xmlns:bl="https://betterlyrics.org/ttml/expression/v1">
  <body><div><p begin="1s" end="3s">
    <span begin="1s" end="3s" bl:intensity="0:0 0.4:1 1:0" bl:stretch="0:0 0.6:0.8 1:0">Hold</span>
  </p></div></body>
</tt>
```

A single number is constant. Otherwise supply up to 64 increasing `time:value` pairs in a span. Time is a fraction of its duration. Values interpolate linearly and hold at the ends. Intensity controls glow and available weight, stretch expands horizontally, emphasis lifts and pitch shifts vertically. All use 0–1 except pitch, which accepts −24 to 24 semitones. The parser ignores malformed channels independently. The corresponding JS field is `part.expression`, for example `{ pitch: [[0, 0], [0.7, 5], [1, 0]] }`.

## Layout, animation and GPU boundaries

Parley resolves script runs, fallback, bidi and wrapping before timing is attached. UTF-8 offsets connect visual clusters to logical parts. If a ligature spans several cues, its coverage is split at shaped advances. Native mode keeps text and click targets in line shells for accessibility and scrolling. The host still supplies sizes, computed styles and credit layout. The compatibility adapter creates detached word handles on demand. No hidden letter elements are measured in native mode.

Rust caches up to 512 paragraphs covering up to 64 KiB of source text. On width changes it can rewrap shaped text and defer construction of glyph lists until the lines enter the render window. Swash caches glyph masks by font, glyph, size and variations with an 8 MiB image budget. Sampled variable weights use one RGB strip per two adjacent intervals. Adjacent strips share an endpoint so the shader can blend both samples with a single texture read. Direct rendering keeps a single mask per glyph and reuses unchanged line textures. Stretch offsets neighbouring parts in visual order within a row while wrapping stays fixed. The fill, sweep and glow reuse the deformed quads. Both graphics implementations consume the same draw list, allocator and quad shader.

## Checks and measurements

For a native build, put local fonts in the ignored `demo/public/fonts/` directory. The same options work as query parameters on the development compare page. The benchmark checks for active native layout and visible pixels after measuring.

```sh
pnpm build
BRACCATO_TEST_FONTS=/path/Latin.woff2:/path/Arabic.woff2 pnpm exec tsx tooling/browser/native-fonts.ts
pnpm -C packages/core-rs build:native
pnpm bench --scenarios kettle:better-lyrics --start 9 --warmup 1.5 --seconds 4 --runs 3 --expressive --fonts Variable.ttf
BRACCATO_TEST_FONT=demo/public/fonts/Variable.ttf pnpm exec tsx tooling/browser/expressive.ts
BRACCATO_TEST_FONT=demo/public/fonts/Variable.ttf pnpm exec tsx tooling/browser/layout-cost.ts
cd packages/core-rs
BRACCATO_TEST_FONTS=/path/Latin.ttf:/path/Arabic.ttf cargo test --lib --all-features -- --include-ignored
```

### ROG playback measurements

Chrome on Linux, Intel Arc integrated GPU, Vulkan enabled, WebGPU explicitly enabled, device scale 1.25, 1520 × 850 canvas. Kettle with the Better Lyrics theme, three interleaved runs per configuration, playback from second 9, 1.5 s warm-up and 4 s samples. Each value is the median of three runs. Frame CPU and GPU are separate measurements. The original build used the browser's theme font. The native runs used Ubuntu Sans variable with Noto fallbacks. The last two rows used identical cues and keyframes.

| Build | Renderer CPU ms/frame | Submit ms/frame | GPU ms/frame | FPS |
| --- | ---: | ---: | ---: | ---: |
| Original direct WebGL2 | 0.052 | 0.033 | 0.283 | 240.1 |
| Native direct WebGL2 | 0.056 | 0.033 | 0.333 | 240.0 |
| Native expressive direct WebGL2 | 0.061 | 0.034 | 0.398 | 240.1 |
| Native expressive wgpu WebGPU | 0.143 | 0.109 | 0.383 | 239.7 |

The WebGPU and WebGL GPU-time ranges overlapped. One WebGPU sample fell to 206.6 FPS. With profiling disabled, two additional runs measured 0.062 and 0.132 ms of main-thread script per frame respectively for expressive WebGL2 and WebGPU. Two mixed-script runs per backend, covering Arabic, Hebrew, Latin, Greek, Cyrillic, Devanagari and Thai, averaged about 240 FPS on both. These short tests cover steady playback on one device. They exclude font loading, startup cost, battery use and a broad compatibility survey. Keep direct WebGL2 as the default. Measure the native build's download and startup impact before enabling it in an extension.

### Song replacement and resizing

The playback table predates the final paragraph cache and deferred glyph work. After those changes, one more pass over Kettle and the mixed-script fixture per backend produced visible lyrics at 239.7–240.3 FPS. Mean renderer CPU across the two samples was 0.061 ms with WebGL2 and 0.125 ms with WebGPU.

On the same ROG, a separate test replaced a song in a warm view with 100 ten-part lines, then set the view to 65% width and requested layout. Each time below is the median of three interleaved runs. The first draw is the first animation frame reporting quads. Pixel checks ran separately after 18 frames. These timings include scheduling and exclude font loading.

| Direct WebGL2 build | Descendant elements | Synchronous replacement | First draw after replacement | First draw after resize |
| --- | ---: | ---: | ---: | ---: |
| Original browser layout | 6,296 | 16.25 ms | 29.21 ms | 4.79 ms |
| Rust with paragraph cache | 106 | 4.61 ms | 18.89 ms | 8.38 ms |
| Rust with cache and deferred glyphs | 106 | 5.54 ms | 21.09 ms | 6.58 ms |

Deferring glyphs improved resize latency at some cost to the initial draw. Resizing still takes longer than browser layout. The layout-cost check above runs the same kind of workload in a headless, fixed-size harness with three different sets of line numbers. Omit the font variable for the default build. Its mount, refresh rate and element counts differ from the ROG demo. Compare runs within one environment.

### Native optimization follow-up

On the same ROG, the optimized renderer packs actual ink bounds with a filtering margin. Spaces retain their advances. Clusters that move together share a quad within a run. Animated letters, direction changes, clipped ligatures and timing boundaries retain independent quads. The renderer also reuses each part’s transform and colours, and reads cosmetic styles when a line enters the render window.

Chrome with the integrated Intel GPU, direct WebGL2, expressive keyframes, and the extension’s default letter wave disabled. Each version ran three times on Kettle and three times on the mixed-script fixture in alternating order. Values are medians of the six 4-second runs after 1.5 seconds of warm-up. Both versions used the same supplied TTFs. Each run checked native activation and visible pixels. These results exclude font preparation.

| Per frame | Before | Optimized |
| --- | ---: | ---: |
| Renderer CPU | 0.0572 ms | 0.0514 ms |
| GPU | 0.3290 ms | 0.2405 ms |
| FPS | 239.9 | 240.1 |

The CPU ranges overlap. The GPU ranges in this run were 0.299–0.395 ms before and 0.233–0.276 ms after. A second experiment pairing adjacent Gaussian taps increased median GPU time from 0.244 to 0.263 ms, so the shader retains individual taps. With letter waves enabled the separate trimming and animation cache test measured 0.331 and 0.268 ms respectively before batching.

A fresh interleaved test of the 100-line fixture above used five samples per build.

| Layout | First draw after replacement | First draw after resize |
| --- | ---: | ---: |
| Browser | 26.71 ms | 4.50 ms |
| Previous Rust | 17.43 ms | 6.77 ms |
| Optimized Rust | 12.44 ms | 5.71 ms |

The direct WebGL2 configuration keeps antialiasing, depth, stencil and drawing buffer preservation off. The page supplies premultiplied glyph coverage. The low-power GPU preference and standard WASM SIMD remain enabled. The results characterize one laptop and two test songs.

### Native module size

For the automatic WebGL2 build, the native WASM fell from 5,927,559 to 2,660,594 bytes (55% smaller). Gzip at level 6 gives 3,347,431 and 1,122,032 bytes respectively. The immediate browser WASM stayed at 595,996 bytes. These figures exclude font assets. The extension's 1 MiB per-asset warning still applies to the uncompressed native module.

A control build with all segmentation dictionaries disabled removed 3,071,132 bytes, including 3,057,733 bytes from the data section. The packaged build extracts the Thai trie and alphabet from the same ICU data on the build host. It limits inlining in font parsing, shaping and WOFF2 dependencies while retaining speed optimization in the renderer. The atlas uses outline masks directly to avoid linking unused bitmap and colour paths.

The ROG playback comparison used the same two songs and six runs per build as the optimization follow-up. Median FPS was 240.15 in both cases. Median CPU time was 0.050 and 0.052 ms per frame, GPU time 0.270 and 0.254 ms. Both timing ranges overlapped. Optimizing the entire module for minimum size increased median CPU time from 0.050 to 0.058 ms in a separate test. For the selected build, three repetitions of paused Latin, mixed Arabic with digits, and Thai samples produced identical pixel checksums to the original.

### GPU glyph rasterization

The standard build enables the `gpu-raster` Cargo feature in the separately loaded native module. The small browser module still uses Canvas 2D for text. It uses direct WebGL2 by default. Add the `webgpu` feature to use browser WebGPU. Rust still handles bidi, line breaks, shaping, variable font coordinates and outline flattening. For each native line it uploads the edge lists and draws one instanced strip per glyph mask into the line texture. A fragment shader integrates signed pixel coverage, using only the edges in the current four-row band. Repeated glyphs share edges even when their subpixel positions differ. The same shader supports exact weights and RGB weight samples.

Mixed canvas content and complex or oversized outlines use CPU masks. If a WebGL2 driver cannot compile or link the glyph shader, native layout stays active with CPU masks. WebGL2 reads edges from an RGBA32F texture with nearest sampling. WebGPU reads a storage buffer. Both rasterize into RGBA8 using the same coverage shader. `Renderer.stats().gpuGlyphs` counts submitted mask instances since creation, including weight samples. A steady count during playback is expected when the line textures stay cached. Both WebGPU builds defer smaller texture levels until a blur requests them.

To exercise the comparison page with a local variable TTF in `demo/public/fonts/`, build each variant above separately, then run the following for each. Use `build:cpu-raster` as the WebGL2 CPU control and `build:native` for GPU masks. Replace `exact` with `9` to check sampled weights.

```sh
pnpm bench --expressive --fonts Variable.ttf --weight-stages exact --scenarios kettle --start 9 --runs 3
```

After a regular build, run the following from the repository root with local WOFF2 fonts. The test forces the WebGL2 glyph shader to fail in one renderer and compares its CPU masks with the default GPU path. It covers mixed Arabic and Latin text, exact and sampled weights, seeking, and switching back to canvas text.

```sh
BRACCATO_TEST_FONTS=Variable.woff2:Arabic.woff2 pnpm exec tsx tooling/browser/glyph-raster.ts
```

#### Material Pulse hardware measurements

Four interleaved rounds on Chrome 159 for Linux used Intel Arc integrated graphics (Xe-LPG), a 540 × 740 CSS pixel panel at DPR 1.25, Google Sans Flex Rounded and 14 word-timed lines. Each of the four paths ran first once per weight setting. These measurements used the compact native dictionary set throughout. The dedicated build commands above include the full dictionaries.

Each column gives the median of four runs. The fixed workload started at second 8 after a 1.25 s settling period and stepped through 480 frames at 120 time steps per second. The two GPU rasterizers each submitted 39,190 glyph masks in every exact-weight sequence. Live FPS comes from separate 3.2-second playback samples with profiling off.

| Weights | API and glyph rasterizer | Raster CPU ms/frame | Renderer CPU ms/frame | p95 CPU ms/frame | Live FPS |
| --- | --- | ---: | ---: | ---: | ---: |
| Exact | WebGL2, CPU | 0.471 | 0.509 | 1.098 | 261 |
| Exact | WebGL2, GPU | 0.224 | 0.257 | 0.538 | 268 |
| Exact | WebGPU, CPU | 0.612 | 0.694 | 1.415 | 269 |
| Exact | WebGPU, GPU | 0.288 | 0.365 | 0.755 | 267 |
| 9 | WebGL2, CPU | 0 | 0.041 | 0.110 | 266 |
| 9 | WebGL2, GPU | 0 | 0.031 | 0.078 | 256 |
| 9 | WebGPU, CPU | 0 | 0.078 | 0.195 | 263 |
| 9 | WebGPU, GPU | 0 | 0.079 | 0.190 | 272 |

Raster CPU includes preparing and uploading masks or edges. The renderer's GPU timers omit mask generation. To include GPU execution, the fixed workload also waited for submitted work every 24 frames. For exact weights, elapsed time per frame fell from 0.667 to 0.500 ms on WebGL2 and from 0.896 to 0.662 ms on WebGPU. Compare those elapsed times within each API because WebGL2 used a one-pixel readback and WebGPU used queue completion.

The nine-stage runs reused cached masks throughout playback. Initial profiled raster CPU time fell from 31.8 to 17.2 ms on WebGL2 and from 34.8 to 22.1 ms on WebGPU. Live FPS ranges overlapped. One nine-stage WebGL2 GPU run fell to 169 FPS. This single-adapter test supports a CPU saving for exact weights, with no clear live FPS winner.

At second 9.025, WebGL2 and WebGPU GPU masks produced identical RGB captures in both modes. Comparing WebGL2 GPU masks with CPU masks, the largest channel difference was 9/255 for Latin lyrics and 8/255 for a mixed Arabic and Latin fixture with stronger blur. The compact GPU rasterizer added 5.5 KiB gzipped on WebGL2 and 4.3 KiB on WebGPU, relative to each API's CPU-mask build. The default native module now uses WebGL2 GPU masks.
