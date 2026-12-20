# Expressive lyrics

Rust shapes, wraps and paints glyphs for both web and [offscreen rendering](README.md#render-a-png-without-a-browser).
The web package prefers WebGPU in a secure context and falls back to WebGL2.

## Fonts

The web renderer starts with no fonts. The transcript is always available to screen readers.
It becomes visible in system fonts after 400 ms without fonts or immediately on a required
subset failure. Passing an empty font array starts a new wait. Native and
offscreen rendering still support the bundled Latin face.

Supply ordered SFNT byte arrays through `element.fonts` or `createLyricsRenderer({ fonts, ... })`.
For automatic loading, configure the host before creating views.

```js
await load(undefined, {
  fonts: [
    { url: "/fonts/primary.woff2" },
    { url: "/fonts/arabic.woff2", match: /\p{Script=Arabic}/u },
  ],
  themeFonts: {
    fontOrigins: ["https://fonts.gstatic.com"],
    stylesheetOrigins: ["https://fonts.googleapis.com"],
  },
});
```

Requests for external theme fonts require explicit origins. Use an upright HTTPS `@font-face`
or a leading `@import` and select the family with `--blyrics-font-family`.
The host matches script coverage locally and reflows with available fonts as downloads finish.

For a persistent cache, return stable slice keys from `subsets(text, language)` and supply
`readSubset(key)` to return WOFF2 or decoded SFNT bytes. A cache owner can call
`decodeWebFont(bytes)` after `load()` to store the decoded font. In the browser, missing
characters use the system sans-serif font until the matching slice arrives. Failed slices
retry when the browser comes online or a new song requests them.

## Theme keyframes

Set the following CSS through the element's `theme` or the adapter's `setTheme`. Use top-level keyframes. Rust imports tracks on theme changes. Rust samples the resulting property tracks at the current media time, including after a backwards seek.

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

- The targets are `line`, `word` (a joined group of timed spans), `syllable` (one timed part) and `letter` (a grapheme where the script allows independent motion). Joined scripts keep word-level motion.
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

The two line lists share the distance, side, step and easing controls of `--blyrics-line-opacity`. Width scales around the alignment edge or center. The default `word` scope uses the first and last timed spans of a word. In `letter` scope each letter uses its fraction of the timed part, in reading order. Connected scripts keep one weight across the word. Start is a fraction of the cue duration. Short letters get the full attack duration, so neighbouring pulses can overlap. Word scope caps the attack at the remaining cue duration. The hold (default 0ms) starts once both the attack and the cue have finished. Attack and settle accept separate CSS easing functions. The defaults are `ease-out` for the attack and a quadratic ease-out for the return to rest. Weight adds to the current weight and clamps to the sampled range of 100–900. A width of `0.05` expands each non-joining part by 5% and shifts its neighbours. Wrapping stays fixed. Letter scope shifts neighbours in visual order and compresses only rows that would overflow. Allow room for expansion when using word scope. Browser layout samples alternate weights on its staging canvas. Use a variable face for the smoothest result.

### Font weight quality

Set `--blyrics-font-weight-stages` on `.blyrics-container`. This setting applies to animated weight from line effects, keyframes, timed pulses and expression cues. Use a variable font with a weight axis.

- `3` is the default. It caches the light, resting and heavy weights and blends the nearest two.
- Integers from `3` through `17` select the total sample count. The resting weight stays on the grid. With a resting weight of 500, `9` samples every 100 units from 100 through 900. More samples reduce visible doubling at intermediate weights and use more texture space.
- `exact` disables weight blending. The renderer draws the requested weight directly and refreshes the line texture when its weights change. This costs more during playback, especially on long lines. `none` and `0` are aliases. Other unsupported settings fall back to `3`.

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

Rust maps shaped clusters to the timed parts. Width pulses shift neighbours in visual order within each row. Animation preserves the measured line breaks. The fill, sweep and glow share the transformed quads.

The GPU rasterizes outlines into texture pages. Exact mode updates the glyphs whose requested weights changed. WebGPU reuses unchanged blur regions and generates smaller texture levels only when a blur needs them.

## Checks and measurements

Run these from the workspace root with a local variable WOFF2 font for the pulse check.

```sh
pnpm build
pnpm exec tsx tooling/browser/expressive.ts
BRACCATO_TEST_FONT=/path/to/Variable.woff2 pnpm exec tsx tooling/browser/pulse.ts
pnpm exec tsx tooling/browser/glyph-raster.ts
pnpm exec tsx tooling/browser/layout-cost.ts
pnpm bench --expressive --weight-stages exact --scenarios kettle --start 9 --runs 3
```

### HDR highlights

Set the gains independently on the container.

```css
.blyrics-container {
  --blyrics-active-hdr-gain: 1.5;
  --blyrics-glow-hdr-gain: 2;
}
```

Gains are linear-light multipliers from 1 to 4, defaulting to 1. The active gain covers the sung color and instrumental fills. The glow gain affects the light entering the blur. Neither changes alpha. Image colors and background colors stay unchanged.

A gain above 1 requests an extended sRGB `rgba16float` canvas when the display matches `(dynamic-range: high)`. The renderer checks the browser's tone mapping configuration and falls back to its preferred SDR format if extended output is unavailable. Changing screens or themes updates the output. `renderer.stats().hdr` reports the selected canvas mode. The actual brightness depends on the OS and display. The 2D `snapshot()` API stays SDR.

Run `pnpm exec tsx tooling/browser/hdr.ts` after a build to check switching, fallback and the float values written to the canvas.
