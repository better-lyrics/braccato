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
- A reference takes a name, optional duration and delay in seconds or milliseconds, `stagger(time)`, repeat count from 1 to 256 and `alternate`. Without a duration, one cycle lasts as long as the target. A comma separates up to 16 clips per target. The first line change eases like later changes. A clip can finish after its line ends. The built-in motions still apply.
- Each property has its own stops. For raw CSS, use transforms, opacity, numeric font weight or the glow multiplier. Per-stop timing accepts the existing CSS easing functions including cubic Béziers and linear stop lists. Missing endpoints rest at identity or the base weight. Stops default to linear interpolation. Prefer explicit values over CSS variables inside keyframes.
- `expression(intensity)` replaces the time fraction with a cue value. It needs a timed part. A missing cue leaves the clip at rest. `--blyrics-expression-strength` scales the built-in interpretation from 0 to 2, with 1 as default. Zero disables authored input. Reduced motion disables custom clips and cues.

### Structure inputs in Better Lyrics

Follow **line → word → syllable → letter**. A syllable is a separately timed part of a word, not a linguistic syllable. A letter is one visible character (grapheme cluster). Indices start at zero. Each target can read its own inputs and those of its ancestors.

- `line.words` counts words across all wrapped rows.
- `word.index` locates the word in the line. `word.syllables` and `word.letters` count its timed parts and letters.
- `syllable.index` locates the part in the word. `syllable.letters` counts letters in that part.
- `letter.index` counts from the start of the word. `letter.syllable-index` restarts at each part. In “Ne” + “ver”, the “v” has indices 2 and 0.
- `letter.duration` divides `syllable.duration` by `syllable.letters` in milliseconds. Use `highlight.duration` for the visible sweep, which depends on the highlight settings.

The editor suggests replacements for removed names. Review `letter.index` by hand because its spelling is still valid.

| Previous spelling | Use now |
| --- | --- |
| `cluster` target | `letter` |
| `cluster.index` | `letter.index` |
| `cluster.count` | `word.letters` |
| `cluster.progress` | `letter.progress` |
| `letter.count` | `syllable.letters` |
| `letter.index` within a timed part | `letter.syllable-index` |

### Formula and effect timelines

The Better Lyrics compiler translates `@lyrics` into the renderer’s CSS properties, keyframes and bounded `formula(…)` programs. Compile the Rics examples before calling `setTheme`. The renderer validates units, operations and stack depth at theme load.

Numeric settings accept formulas using inputs available on the target. Bare times default to milliseconds. Replace `scroll { early-seconds: 0.67; }` with `scroll { early: 670ms; }`. Use `passive-scroll-line-duration` instead of `passive-scroll-seconds-per-line`. Drop the trailing `-s` from both passive pauses, the reset duration and the lyric ending threshold. Multiply old bare seconds by 1000 or write an explicit `s`. The compiler still emits seconds for the host settings keyed in seconds. In animation shorthand the first two numbers are duration and delay. Use `lift 320ms 0ms 2` to repeat twice without a delay. Translations in `rem` use the host root font size, while `em` uses the text size. Use `calc(…)` to group an expression, especially a duration, delay or stagger in an animation list. Geometry resolves at layout. Use motion for changes during playback.

In `word`, `pulse` is shorthand for additive weight and width keyframes. Set `attack: letter.duration * 2;` in letter scope for a proportional rise. A pulse `timeline` drives the whole attack, hold and settle cycle from 0 to 1. Use explicit keyframes and `animation-timeline` for custom stops.

Use `timeline` inside `highlight` or `glow`, `wobble-timeline` on `word`, `wave-timeline` on the instrumental ring and `dot-timeline` on the instrumental. Supply progress directly, for example `glow { timeline: syllable.progress; }`.

```css
@lyrics {
  word {
    pulse {
      scope: letter;
      weight: 180;
      width: 0.08;
      attack: letter.duration * 2;
      hold: 100ms;
      settle: 500ms;
      timeline: syllable.elapsed / max(900, syllable.duration);
    }
  }
}
```

For a custom pulse, replace the shorthand with this clip. Its peak falls at 40% of a window that lasts at least 900 ms, giving even a short sweep a 360 ms rise.

```css
@lyrics {
  @keyframes expand {
    from { font-weight: +0; width: combine(0); easing: ease-in-out; }
    40% { font-weight: +400; width: combine(0.125); }
    to { font-weight: +0; width: combine(0); }
  }
  letter {
    animation: expand;
    animation-timeline: (syllable.elapsed - highlight.start) / max(900, highlight.duration / 0.4);
  }
}
```

Use line inputs for transitions and instrumental timing. Scroll durations can read signed `line.distance`. Each clock exposes signed elapsed time and duration in milliseconds. `letter.position` runs from −1 on the left to 1 on the right. Highlight start and end are offsets from the syllable onset.

Timing-only pulse settings and eligible letter windows resolve at layout. Elapsed time, playback rate and expression cues can change each frame. A clip’s `animation-timeline` samples its stops at a fraction clamped to 0–1. A false `when(…)` skips just that clip. Reduced motion disables custom motion.

Playback position is in seconds, viewport size in CSS pixels and scroll velocity in CSS pixels per second (positive upward). Intensity, emphasis, stretch and pitch default to zero in formulas. Line formulas read cues from the first active main part with expression data.

Without a timeline, a letter pulse starts relative to its share of the timed part. Short letters get the full attack and can overlap. Word scope caps the attack at the remaining cue duration. Hold starts after both attack and cue finish. Attack and settle accept separate easing curves. Connected scripts keep one weight across the word.

### When animations overlap

Start with the line, active and focus values. Apply pulse, wobble and the glow envelope next. Then read motion formulas and clips on the same target in declaration order, left to right within an animation list. A plain value replaces the earlier value for that property. `combine(…)` adds or multiplies using the table below. A later plain value can replace that contribution too.

```css
@lyrics {
  @keyframes lift { 50% { translate-y: -0.04em; } }
  @keyframes accent { 50% { translate-y: combine(-0.02em); } }
  letter {
    animation: lift, accent when(playback.rate > 1);
    handoff: 120ms;
  }
}
```

When a guard changes or a competing clip starts or ends, the renderer blends from the last visible pose for 100ms by default. Set `handoff` on the target from `0ms` (instant) to `5s`. The first sample starts at the current pose.

The editor warns about overlapping plain values and offers a `combine()` fix. Apply it at each stop that should stack. Compound transforms and easing names cannot combine. Use separate time windows or complementary guards. A definite collision is an error, and uncertain overlap gets a warning and a handoff. Easing curves on independent properties can differ.

### Combining effects

In keyframes, motion formulas and focus, `combine(…)` stacks with the underlying value. A leading plus is shorthand (`font-weight: +180`). Use `combine(-50)` to subtract weight. Colors, easing names and compound transforms cannot combine.

| Rule | Properties |
| --- | --- |
| Add | `font-weight` (weight units), `width` (fraction of original advance), `letter-spacing` and `translate-x` / `translate-y` (px or em), `blur` and `glow-radius` (px), `hue-rotate` (degrees) |
| Multiply | `scale`, `scale-x`, `scale-y`, `opacity`, `glow`, `hdr-gain`, `brightness`, `saturate` |
| Add | `rotate`, `skew-x`, `skew-y`, `direction` (degrees), `sepia` (0–1), `feather`, `radius-to`, `shadow-x`, `shadow-y`, `shadow-blur`, `border-width`, `border-radius` (px) |
| Multiply | `glow-opacity`, `plate-scale`, `plate-scale-y` |
| Replace | Text, glow, box, backdrop and shadow colors, `text-shadow`, origins, font axes, plate bands, clip and keyframe |

### Paint tracks

Use `letter { active-color: mix-color(#f60, #0cf, letter.progress); }` inside `@lyrics` for an OKLab transition. Choose unsung, active, upcoming, past or backing ink separately. The shader blends the two sides of each letter’s sweep. Animate glow color, long color, opacity and end radius separately from the text. A shadow takes X, Y, blur and color. Rotation and skew use a two-coordinate `transform-origin`, centered by default.

Use `axis-wdth`, `axis-ROND`, `axis-opsz`, `axis-slnt` or a custom four-character tag in font design units. Up to four axes per glyph share the mask cache with weight. Each axis has 17 stages and missing tags emit a browser warning. Use scale for motion that would otherwise change font size or line height.

Backing, translation, romanization, credits and instrumental clips use the line clock. On a line, animate background, border, radius and solid backdrop color. On hover, drive plate scale, origin, bands, polygon or accent and tail colors from plate progress. Themes without paint tracks retain the ordinary glyph pipeline and instance format.

Keyframe `width` and `letter-spacing` shift neighbors in visual order, anchor the alignment edge or center and compress a full row to fit without rewrapping. Use `scale-x` to stretch glyphs in place.

For direct CSS, `--blyrics-line-weight` and `--blyrics-line-scale-x` use the distance, side, step and easing controls of `--blyrics-line-opacity`. A pulse adds weight to the focused or active weight within the 100–900 range.

### Font weight quality

Set `--blyrics-font-weight-stages` on `.blyrics-container`. This setting applies to animated weight from line effects, keyframes, timed pulses and expression cues. Use a variable font with a weight axis.

- `3` is the default. It caches the light, resting and heavy weights and blends the nearest two.
- Integers from `3` through `17` select the total sample count. The resting weight stays on the grid. With a resting weight of 500, `9` samples every 100 units from 100 through 900. More samples reduce visible doubling at intermediate weights and use more texture space.
- `exact` disables weight blending. The renderer draws the requested weight directly and refreshes the line texture when its weights change. This costs more during playback, especially on long lines. `none` and `0` are aliases. Other unsupported settings fall back to `3`.

All modes keep the original shaping, line breaks and timing. Width pulses still shift neighbours within a row. Changing the stage count does not change the duration or easing of an animation.

## Upcoming rows and credits

In scroll mode, set `--blyrics-line-lead-blur` to the target radius. Add
`--blyrics-line-lead-blur-duration` (for example `600ms` or a timing formula)
and `--blyrics-line-lead-blur-easing` (for example `ease-out`) to ease from
the current blur into that radius. The ramp ends when focus activates, by
default 500ms before the lyric. Upcoming filter steps such as
`--blyrics-line-blur-after-step: lines 600ms` count back from the same point.
Without a duration, lead blur still switches on during the two-second lead.

`--blyrics-credits-margin-top` adds space above the credits in the scroll flow.
`--blyrics-credits-hover-color` and `--blyrics-credits-hover-opacity` override
the corresponding values while the pointer is over the credits. Keep the footer
inside the renderer host. For karaoke plates, use the stage layout event’s
text bounds and add your own padding.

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

Use `when hdr` when the display reports high dynamic range and the browser accepts extended WebGPU output. `when sdr` covers every other case, including WebGL2. Moving the window or changing display mode selects the matching rules live. Combine either condition with other groups, using one range per nesting path.

Compile this Rics example and pass its rules to `setTheme`.

```css
@lyrics {
  when hdr and richsync {
    @keyframes flare {
      40% { hdr-gain: 2.5; }
    }
    line:active { hdr-gain: 1.25; }
    word {
      hdr-gain: 1 + expression.intensity;
      glow { enabled: true; hdr-gain: 1.5; }
    }
    letter { animation: flare when(letter.duration > 300ms); }
  }
  when sdr { line:active { color: #fff4dd; } }
}
```

`hdr-gain` multiplies linear light. Values start at 1 and the product caps at 4. A letter at 2.5× on a 2× word reaches 4×. Opacity, backgrounds and images stay unchanged. SDR ignores gain.

- Use motion formulas on `line`, `word`, `syllable` and `letter`, focus formulas or keyframes to brighten both text and its glow. A missing endpoint returns to 1. Timing-only gains resolve at layout. Live inputs such as intensity follow playback.
- `line:active` controls the sung color and instrumental fill. `word { glow { … } }` controls light entering the blur. Each multiplies with motion on its own layer.
- Set `hdr-gain` directly on `backing`, `translation`, `romanization`, `instrumental` or its `ring`. The ring multiplies the instrumental fill gain.

A matching theme that can exceed 1 requests a 16-bit extended sRGB canvas, even between peaks. Neutral themes keep the preferred 8-bit format. Actual brightness depends on the display and OS.

For direct CSS, the two independent base gains are `--blyrics-active-hdr-gain` and `--blyrics-glow-hdr-gain`. The vertex shader applies per-glyph motion gain to text and halo masks before filtering. With display-scoped rules, `braccato:dynamic-range` reports the selected scope in `event.detail.hdr`. Check `renderer.stats().hdr` for the actual canvas format. A 2D `snapshot()` stays SDR.

Run `pnpm exec tsx tooling/browser/hdr.ts` after a build to check scope switching, fallback and the float values written to the canvas.
