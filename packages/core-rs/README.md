# @braccato/core 2

The braccato lyrics renderer rewritten in Rust and drawn with WebGL2. From 2.0, this is
`@braccato/core`, in beta under the npm `beta` tag (`npm i @braccato/core@beta`) while `latest` stays
on 1.x. It shows the same lyrics the same way as the 1.x DOM renderer ([`packages/core`](../core),
kept in this repo as the private `@braccato/core-dom`): the same layout and wrapping, syllable sweep, glow, word
wobble, letter wave, line scale, autoscroll glide, background vocals, timed romanizations,
translations, instrumental note, credits and stage layout. It does all of that from one canvas, so a
playing song costs no style, layout or paint work per frame.

The glow is the one from 1.16.11, restored in PR #112: a single drop shadow of the lit word whose
radius shrinks from `--blyrics-highlight-glow-radius-from` to nothing.

## Use

### As 1.x's renderer

The package's main export has 1.x's renderer interface, so a consumer written against 1.x upgrades
by loading the wasm first:

```js
import { createLyricsRenderer, injectTranslation, load } from "@braccato/core";

await load(); // or load(wasmUrl), or loadSync(bytes); the file is "@braccato/core/wasm"
const view = createLyricsRenderer({ document, window, host: { getScrollElement: () => scroller } });
view.setLyrics(lyrics, { mount, songKey: videoId });
view.tick(player.currentTime, { isPlaying: true, eventCreationTime: Date.now() });
injectTranslation(document, view.lines[3].lyricElement, "…", "en");
view.scheduleLyricPositionUpdate(() => true, () => {});
```

`createLyricsRenderer`, `injectTranslation`, `injectRomanization`, `removeTranslation`,
`removeRomanization`, `resetPlaybackClock` and `resumeAllAutoscroll` take what 1.x's do, and the
leaf modules `@braccato/core/constants`, `/text`, `/themeSettings` and `/util` and the stylesheets
under `@braccato/core/styles/` are 1.x's own. What is different underneath:

- The renderer draws on its own animation frames, so `tick` only hands it the player snapshot (time,
  play state, and when it was read); frames in between carry the time forward. Ticking at 20 ms is
  as smooth as ticking every frame.
- `lines` are records over the Rust song rather than core's render state: `lyricElement`, `parts`,
  and `time` and `duration` in seconds, where writing `time` moves the line or word. The elements are
  the invisible layout DOM's (below), so their `dataset` is the host's to use.
- Decorations are hung on a line with this module's `inject*`, not written into the element, and
  are applied together on the next frame, sliding the lines they move.
- `setTheme` always returns false: the renderer keeps the lyrics and rebuilds them itself.
- Lyrics given with the `songKey` of the song on screen are swapped in: lines the two share keep their
  elements, state and decorations, a changed line is rebuilt in its old element, the line in view
  holds still and the others slide. A line keeps what was hung on it only while it is the same lyric:
  one retimed keeps it, one whose words or own decorations changed starts bare.
- A view can live in another window (Document Picture-in-Picture): it draws on that window's frames
  and resolves fonts against its document.

### As a custom element

```html
<audio id="player" src="song.mp3"></audio>
<braccato-lyrics source="#player"></braccato-lyrics>

<script type="module">
  import { defineLyricsElement, load } from "@braccato/core/element";

  await load();
  defineLyricsElement(); // or defineLyricsElement("my-lyrics")
  document.querySelector("braccato-lyrics").lyrics = lyricsArray;
</script>
```

The element takes the same `Lyric[]` as `@braccato/core` and keeps most of its surface:

| Property        | Notes |
| --------------- | ----- |
| `lyrics`        | `Lyric[]`. Writing it builds the view. |
| `lyricsOptions` | `{ noLyrics?, language?, songwriters?, songKey? }`, read by the next `lyrics` write. |
| `source`        | A media element or a selector for one. It drives the clock. |
| `currentTime`, `playing` | Drive the clock by hand when there is no `source`. |
| `tickOptions`   | `{ lyricOffset?, globalLyricOffset?, richsyncOffsetTrim?, lineOffsetTrim?, playbackRate?, smoothScroll?, passiveScrollEnabled? }`. The trims, in seconds, come off the theme's lead (below). |
| `theme`         | A stylesheet: `--blyrics-*` custom properties, and `/* blyrics-key = value; */` settings in comments. |
| `host`          | `{ getScrollElement? }`, the element autoscroll moves. Without it, the nearest scrollable element, which can be the element itself (`overflow-y: auto` and a height on it). |
| `layout`        | `"scroll"` or `"stage"`. Also an attribute. |
| `decorations`   | `{ translations, romanizations }`: whether to show the lyrics' own `translations` and `romanization` / `timedRomanization`. Both on by default. |
| `renderer`      | The Rust `Renderer`, which has `resumeAutoscroll()`, `relayout()`, `timingOffsets()`, `setProfiling(on)`, `stats()` and `takeProfile()`. |

Properties written before the element is defined, as a page that imports it lazily may write them,
are applied once it connects. `@braccato/core/element` has types, which name each event's `detail`.

It dispatches the same events: `braccato:lyrics-loaded`, `braccato:line-click`,
`braccato:scroll-state`, `braccato:stage-layout` and `braccato:error`. A line click's `timeS` is the
player time to seek to, to the microsecond.

Lines light ahead of the player by the theme's `--blyrics-richsync-timing-offset` (word-synced,
0.15s by default) and `--blyrics-timing-offset` (line-synced, 0.115s), less the trims in
`tickOptions`. `renderer.timingOffsets()` answers `{ richsync, line }`, the leads as the lines resolve
them before the trims, so a host that wants none while paused can trim them all off without reading
the theme's CSS.

A scroll of the scroll element that autoscroll did not cause pauses autoscroll, as a reader's
does, with a `braccato:scroll-state` event and `blyrics-user-scrolling` on the container. Scrolls
in the 600 ms and two frames after the lines are built or measured again are taken for the page
settling (a position clamped to new content) and ignored, so a test that scrolls as a reader waits
that long first.

Anything the host puts in the container stays ordinary, visible DOM (a footer, buttons), and so does
anything it puts in the credits (a source card), which moves with the credits on the stage. The
lines' text is transparent rather than hidden, so it can be selected and copied.

See [Expressive lyrics](EXPRESSIVE.md) for playback keyframes, TTML cues, automatic font loading and Rust text layout and the WebGPU build.

## Theming

The browser wraps and measures each lyric line in a transparent copy of the 1.x markup.
WebGL draws the visible text on a canvas. Keep selectors that set fonts, spacing or theme
variables on those elements. For example, this rule limits the glow to held words.

```css
.blyrics-word-highlight:not([data-long-word]) {
  --blyrics-glow-color: transparent;
}
```

The renderer [reads some CSS properties directly](#which-css-properties-carry-over), including
translation colours. For line opacity, filters and animation, use the controls below. The layout
elements never get `.blyrics--active`, `.blyrics--animating`, `.blyrics--paused` or `[data-word-state]`.
The comment setting `blyrics-image-highlights = true;` still fills the instrumental note with
`--blyrics-highlight-image`.

### Line effects by distance or time

For synced lyrics in the scrolling view, set lists on `.blyrics-container`. Each list starts
with the sung line's value. By default, each subsequent value is one line farther away.
The effects ease off while the reader scrolls. Stage mode positions and fades lines separately.

```css
.blyrics-container {
  /* opacity and blur for the sung line, then 1, 2, 3… lines away */
  --blyrics-line-opacity-after: 1 0.88 0.72 0.52 0.28 0;
  --blyrics-line-blur-after: 0 1.125px 2.5px 4.125px 6px;
}
```

`--blyrics-line-opacity` and `--blyrics-line-blur` apply to both sides, and `-before` / `-after`
replace one side: lines already sung, or still to come. Values between whole lines are interpolated,
the last value holds past the end, and blurs are the standard deviation, as CSS `blur()` takes it.
With line steps, the effects follow the active line's glide. A line keeps its sung appearance
through its last word and any gap before the next line. This keeps overlapping
vocals legible even when autoscroll moves ahead.

`--blyrics-line-scale` (with `-before` and `-after` variants) sets the scale a line rests at
while it is not being sung, in place of `--blyrics-scale`. The sung line still grows to
`--blyrics-active-scale`, from wherever its list left it. Like the line scale itself, it is off where
`--blyrics-animate-line-scale` is 0, as under reduced motion.

By default a step in these lists is one line away from the lines autoscroll follows, so a line ahead
takes the sung line's look as soon as the scroll reaches for it. Give a list a step that is a time and
it counts in that much song time instead: an `-after` list by the time until the line starts, a
`-before` list by the time since it stopped being sung. The latter starts counting at the later
of the next line's start and 50ms after this line ends. For the final line only the 50ms delay
applies. While the line is sung the list holds its first value, wherever the scroll is.

A list uses the first valid step among its own (`--blyrics-line-blur-after-step`), its effect's
(`--blyrics-line-blur-step`) and every list's (`--blyrics-line-effects-step`). `none` or `lines` restores line counting
even when a broader setting uses time, so lists can mix: below, blur and scale ease in by time ahead of
the sung line, and the sung lines fade by line.

```css
.blyrics-container {
  --blyrics-line-effects-step: 1s; /* each value is one more second from being sung */
  --blyrics-line-blur-after: 0 2px 4px 6px;
  --blyrics-line-scale-after: 1 0.96 0.93;
  --blyrics-line-opacity-before: 1 0.4;
  --blyrics-line-opacity-before-step: none; /* counted in lines */
}
```

A step can also be `lines` with a time, such as `lines 1s`, which counts lines until counting time
would put the line nearer to being sung. With a one-second step, the next line keeps the list's
second value until it is a second from starting, then eases to the first by time; a line just sung
fades by time over its first second, once the scroll has moved on, and by lines after that. Lines
further away count in lines as usual. A line counts as sung where either measure says so, or where
the two disagree about its side, so a line the scroll reaches early takes the sung look then, as it
would counting lines.

A time step has no transition of its own: the look is worked out from the lyric clock each frame, so
it moves as its values, step and easing make it, holds while paused, and lands at once on a seek. A
list counting lines moves with the followed lines over the sung line's glide.

Between two values a list goes in a straight line unless it has an easing (a keyword,
`cubic-bezier()` or `linear()`), taken like its step from `--blyrics-line-blur-after-easing`,
`--blyrics-line-blur-easing` or `--blyrics-line-effects-easing`. The first nonempty easing wins.
An unknown value resolves to `ease`. With all three unset, the list uses `linear`.
The easing runs from each value to the next in the order the song
reaches them: toward the sung line on the `-after` side, and away from it on the `-before` side. With
the lists above, `--blyrics-line-blur-after-easing: ease-out` sharpens an upcoming line quickly at the
start of each second and settles into the next value.

### Autoscroll timing

Autoscroll's glide takes the line-scroll comment settings the DOM renderer took:
`blyrics-line-scroll-duration` and its `-above-`, `-active-` and `-below-` versions,
`blyrics-line-scroll-timing-function`, and `blyrics-line-scroll-start-easing` and its side versions.
Lines ahead of the motion are `above`, the line the scroll is for is `active`, and lines behind it
are `below`. By default `above` lines move a little faster than the active one and `below` lines a
little slower, so the lines spread apart and settle. Under reduced motion the side versions are
ignored. As before, a duration can be a `calc()` of `--blyrics-line-scroll-abs-relative-index`,
`--blyrics-line-scroll-relative-index` and `--blyrics-line-scroll-side`. The settings are worked out
once per theme for lines up to 32 away from the active one, and lines further away take the 32nd
line's timing. Giving every side the same duration makes the lines move together:

```css
/* blyrics-line-scroll-duration = 750ms;
   blyrics-line-scroll-above-duration = 750ms;
   blyrics-line-scroll-below-duration = 750ms;
   blyrics-line-scroll-timing-function = cubic-bezier(0.22, 1, 0.36, 1); */
```

The `translate-y` and `end-easing` settings, and `--blyrics-line-scroll-index`, `-active-index`,
`-delta-px` and `-distance-px`, are not read.

### Hover, words and line colours

The line under the mouse can look different, as a `:hover` rule made it in the DOM renderer. Each
value the theme sets replaces the line's own while the pointer is on it, and leaving it unset keeps
the line as it is:

```css
.blyrics-container {
  --blyrics-line-hover-opacity: 1;   /* over the distance opacity */
  --blyrics-line-hover-blur: 0;      /* over the distance blur; px, rem or blur(…) */
  --blyrics-line-hover-scale: 1.04;  /* over --blyrics-scale / --blyrics-active-scale */
  --blyrics-line-hover-color: white; /* the words' inactive colour; the sung part keeps its own */
  --blyrics-line-hover-bg-color: rgb(255 255 255 / 0.1);     /* the line's box, below */
  --blyrics-line-hover-border-color: rgb(255 255 255 / 0.1);
  --blyrics-line-hover-duration: 0.2s;
  --blyrics-line-hover-easing: ease;
}
```

Touch has no hover, so a tap never leaves a line looking hovered.

A few more properties stand in for rules that styled lines and words by state:

```css
.blyrics-container {
  /* other lines while the pointer is over the lyrics or a reader scrolls */
  --blyrics-line-opacity-browsing: 0.5;
  /* distance lists like the opacity ones, applied to the line's colours */
  --blyrics-line-saturate-after: 1 0.9 0.8;
  --blyrics-line-brightness-before: 1 0.8;
}

.blyrics--word {
  /* a sung word, while its line is still being sung */
  --blyrics-word-past-opacity: 0.6;
  /* word-synced words wait here until sung, then rise out of it over their duration */
  --blyrics-word-rest-transform: translateY(3px);
  --blyrics-word-rise-extra-duration: 0.2s;
  --blyrics-word-rise-easing: ease;
}

.blyrics--line, .blyrics--translated {
  /* text-shadow's syntax; drawn once with the line */
  --blyrics-text-shadow: 0 0.3rem 0.5rem rgb(0 0 0 / 0.15);
  /* while the line is sung (over its scale transition), and while it is hovered; none for none */
  --blyrics-active-text-shadow: 0 0 1rem rgb(255 255 255 / 0.4);
  --blyrics-line-hover-text-shadow: 0 0 0.5rem rgb(255 255 255 / 0.3);
}

.blyrics--line {
  /* a box behind the line, over its whole box (padding included), with the line's border-radius */
  --blyrics-line-bg-color: rgb(255 255 255 / 0.06);
  /* a border inside the box's edge */
  --blyrics-line-border-color: rgb(255 255 255 / 0.1);
  --blyrics-line-border-width: 1px;
  /* what the box eases to while the line is sung, over its scale transition */
  --blyrics-line-active-bg-color: rgb(255 255 255 / 0.12);
  --blyrics-line-active-border-color: rgb(255 255 255 / 0.2);
  border-radius: 1rem;
}

.blyrics--translated {
  /* the translation's colour while its line is sung; the romanization's falls back to it */
  --blyrics-translated-active-color: rgb(255 255 255 / 0.85);
}

.blyrics--romanized {
  --blyrics-romanized-active-color: rgb(255 255 255 / 0.7);
}
```

The sung looks stand in for rules on `.blyrics--active`, which the renderer never sets: the box
goes from its own colours to the sung ones and then to the hovered ones, and the translation and
romanization ease to theirs on the line scale's timing.

The shadows, the box, the past opacity and the rest pose are read from each element, so selectors
scope them as they do colours: `[data-layout="stage"] > .blyrics--line` gives only the stage view's
lines a box, for instance. The box's corner is the line's `border-radius` as a length (a percentage
or an elliptical corner reads as square), and a line with nothing to draw, such as an empty blank
line, has no box. The browsing opacity and the distance lists are read from the container.
Each shadow is drawn once with the line and cross-fades with its state, so a sung or hovered shadow
eases in and out rather than moving from one offset to another.

The lyrics can fade out towards the view's top and bottom edges, as a `mask-image` gradient over the
view would make them, without the cost of one: a mask has the browser draw everything under it again
on every frame the lyrics move, where the renderer draws the fade as it draws the lyrics.

```css
.blyrics-container {
  /* how far in from each edge the fade reaches: a length, or a percentage of the view's height */
  --blyrics-fade-top: 50px;
  --blyrics-fade-bottom: 10%;
  /* or both at once */
  --blyrics-fade: 50px;
}
```

Both are 0 by default, for no fade. They are read from the container, so a page can set them on any
element around the lyrics.

For configurable weight sampling and direct rendering, see [Font weight quality](EXPRESSIVE.md#font-weight-quality). For distance-based line weight and horizontal scale, see [Word pulses and line focus](EXPRESSIVE.md#word-pulses-and-line-focus).

Set `--blyrics-instrumental-icon: ring` on the container for a clockwise progress arc. Its track and wave use the inactive and active lyric colors. The arc follows seeks, flattens on pause and near the end, and keeps showing progress with reduced motion. Set `--blyrics-ring-wave-duration` for one lobe to travel (default 700ms), `--blyrics-ring-lobes` for the number of waves (1–12, default 9), and `--blyrics-ring-amplitude` for the displacement in a 24-unit square (0–1.1, default 0.8).

Instrumental lines and the no-lyrics message, which themes restyled with `::before` and `::after`,
take these instead:

```css
.blyrics-container {
  /* note (the default), dots, ring, or text such as "♫" */
  --blyrics-instrumental-icon: dots;
  /* swells to this scale and back once a period while the instrumental plays */
  --blyrics-instrumental-pulse-scale: 1.14;
  --blyrics-instrumental-pulse-duration: 3s;
  /* the icon's opacity at the swell, which breathes with it (1, the default, for none) */
  --blyrics-instrumental-pulse-opacity: 0.6;
  /* the icon's opacity while its break is not playing, easing to 1 as it starts (default 1) */
  --blyrics-instrumental-idle-opacity: 0;
  /* how the note's fill fades in as the break starts */
  --blyrics-instrumental-fill-fade-duration: 150ms;
  --blyrics-instrumental-fill-fade-easing: ease;
  /* in place of the host's message when there are no lyrics, and text drawn above it */
  --blyrics-no-lyrics-text: "No lyrics found";
  --blyrics-no-lyrics-icon: "♫";
}

/* the no-lyrics icon is an element of its own, 4em by default */
.blyrics-no-lyrics-icon { font-size: 6rem; }
```

The wobble and the letter wave have a few more controls. A held word is one sung for longer than
`blyrics-long-word-threshold`, and with `blyrics-long-word-max-letters = 8;` one of at most 8
letters, so a long word like "everybody" is not one however long it is held.
`blyrics-letter-wave = long;` waves only held words; the rest move as one piece.

```css
.blyrics-container {
  /* held words: the outermost letters move this far out at their crest, the rest in proportion */
  --blyrics-letter-wave-spread: 0.04em;
  /* held words that glow: each letter's glow up to 1 + this as bright at its crest */
  --blyrics-letter-wave-glow: 0.8;
  /* word (the default) or syllable: each syllable wobbles on its own, about its own centre */
  --blyrics-word-wobble-scope: syllable;
  /* the wobble lasts --blyrics-wobble-duration plus this many times the syllable's duration */
  --blyrics-word-wobble-duration-ratio: 0.5;
  /* any easing can be a linear() curve, such as a spring */
  --blyrics-word-wobble-easing: linear(0, 0.6 20%, 1.08 40%, 0.98 65%, 1);
}

.blyrics--romanized {
  /* the box behind romanization; transparent for none */
  --blyrics-romanized-bg-color: transparent;
  /* the box's padding and border-radius are the theme's own, as in the DOM renderer */
  padding: 0;
}
```

The glow peak brightens a glow up to its colour fully opaque, so it shows on a translucent glow
colour such as the default. A word's text-shadow moves with the word, but not with each letter's
wave.

### Which CSS properties carry over

The renderer reads the following styles from the layout elements.

- **Romanization box:** the background a theme gives `.blyrics--romanized` fills the box, and
  `background: none` takes the box away. `--blyrics-romanized-bg-color` wins over both. A gradient
  keeps the default box.
- **Alignment:** a line's `text-align` (`left`, `right`, `center`, `start`, `end`) is the theme's
  to change at any specificity. Lines scale about the side their text is aligned to.
- **Translations and romanizations:** each keeps its own colour, and their `opacity` is drawn.
  `display: none` drops them.
- **Spacing:** a theme's padding and margins on lines and translations apply as they did in the DOM
  renderer.
- **Instrumental note:** a `.blyrics--instrumental-icon` rule sizes it, as it sized the DOM
  renderer's icon.
- **Glow colour:** a glow colour set on a word's `::after`, where the DOM renderer drew the glow,
  is read, so `.blyrics--word[data-long-word]::after { --blyrics-glow-color: … }` still makes only
  held words glow.
- **Credits:** their colour can follow `[data-credits-focused]` on the container, as their opacity
  does, and eases with it. In both scrolling lyrics and stage mode, songwriter credits brighten
  over 0.3 seconds by default. Set `--blyrics-credits-fade-duration` on `.blyrics-container` to a
  time such as `800ms` or `1.2s`. Use `0s` to skip the fade. Reduced motion also skips it.

### Translation and romanization entry

Translations and romanizations slide in independently as they arrive. Adding a translation
leaves a romanization that's already visible in place. To show both immediately, set
`--blyrics-animate-decoration-entry: 0` on `.blyrics-container`. The default is `1`.
Reduced motion always skips the slide.

## How it works

Browser layout measures the lines in an invisible copy of `@braccato/core`'s markup, inside the
element. That gives the same wrapping, bidi reordering and font fallback, and it stays in the page
for scrolling, clicks and screen readers. A layout reads the line boxes for scrolling. In the
scrolling view the browser can estimate distant lines' heights until they approach the viewport.
As a skipped line gets its real height, the renderer shifts the lines below it and keeps their
cached text. During playback it releases textures for lines more than 1.25 screens above the
viewport. Manual scrolling keeps three screens in either direction to allow quick reversals.
The renderer measures words and letters as their lines come into view. On a resize or a late
translation, it continues drawing the previous text while it prepares replacement textures in
short browser idle periods. It gives the sung line priority, then other visible lines, distant
timed romanizations and nearby lines to prefetch. A seek to an uncached line draws it immediately.

These tasks share the main thread with the page because measuring text needs the live DOM.
Idle work targets 1 ms for prefetch and 2 ms for visible changes and deferred rows. A complex
line can take longer. Without idle callbacks, the renderer prepares at most one texture per
frame. The host can still read the original words immediately. Timed romanizations on distant
lines become available in `view.lines` as their rows finish.

Browser text is drawn with Canvas 2D and copied into the line pages, an array texture with mipmaps.
The native module shapes text in Rust and rasterizes glyph outlines directly into these pages with
WebGL2. It can fall back to CPU masks without changing shaping or line breaks. The shader tints the
resulting coverage. Exact weight animations redraw a line when its weight changes. Other lines reuse
their cached textures. See [GPU glyph rasterization](EXPRESSIVE.md#gpu-glyph-rasterization).

Every frame, Rust works out each visible line's state from the lyric clock: its scale, how far the
sweep has got, the glow's radius, the wobble and the letter wave. It writes one quad per letter or
word, placed on its line's spot in the pages, and draws them all with one instanced call. The
fragment shader mixes the inactive and lit colours across the sweep's edge.

Glows, the instrumental note's glow and blurred lines are real Gaussian blurs of what is lit (the
letters behind the sweep, the filled part of the note), made on the GPU each frame. What is to be
blurred is drawn with the same quads into an atlas, scaled down so its standard deviation spans 1.5
to 3 texels and reading the matching mip level, blurred across and then down with an instanced pass
each, and drawn back onto the canvas as one quad among the rest. Six glowing words cost about 0.1 ms
of GPU time. After line updates, compositing uses at most four draws for the blur jobs, the two
blur passes, and the canvas. The atlas is only drawn and blurred again when what it blurs changes,
and a frame whose quads are the ones the canvas already shows draws nothing: the canvas keeps its
picture. Lines at rest are not painted again either, only moved with the scroll.

The shader is written in WGSL. `build.rs` parses and validates it with naga, a build-dependency
only, and writes GLSL ES 3.00 for WebGL2, so a shader mistake fails `cargo build` with naga's report
rather than showing up as a compile log in the browser. naga renames the uniform buffer and the
textures, and the build script writes those names out as Rust constants for `gpu.rs` to bind by.
Compositing reads its instances from one buffer, with attributes set up once. A frame uploads
that buffer once and makes only the WebGL calls that change something. On a slow
machine a call costs more than most of the work it asks for. Texture sizes come from
`textureDimensions` in the shader, and the small uniform buffers are written when the canvas
resizes or its fade changes.

| File | What it holds |
| ---- | ------------- |
| `src/model.rs` | The `Lyric` input shapes |
| `src/song.rs` | Lyrics into lines, rows, word groups and timed parts (core's rules) |
| `src/layout.rs`, `src/style.rs` | The hidden DOM and its measurement into drawable slots |
| `src/raster.rs` | Packing native glyph outlines, CPU masks and canvas text for the line pages |
| `src/paint.rs` | What every line looks like at a given moment, as quads |
| `src/scroll.rs` | Autoscroll targets and the per-line glide |
| `src/stage.rs` | The stage layout's roles and motion |
| `src/clock.rs` | Smoothing the media clock between reports |
| `src/shaders/*.wgsl` | The glyph, quad and blur shaders, in WGSL |
| `build.rs` | Validates the WGSL with naga and writes GLSL ES 3.00 and its resource names at build time |
| `src/gpu.rs` | WebGL2: the programs, instance buffers, the line pages and their allocator, the blur atlas |
| `src/renderer.rs` | The view: state, a frame, events |
| `src/profile.rs` | Per-frame timings by phase, for `takeProfile()` and `pnpm bench` |
| `src/lib.rs` | The `Renderer` exported to JavaScript, and its event wiring |
| `js/element.js` | The custom element |

## Cost

Measured with `pnpm bench` on an Intel Arc iGPU (Meteor Lake) in Chrome: a 1632 × 1000 canvas at
device pixel ratio 1.33, 240 Hz, the song playing. Medians of three 15 s runs:

| Demo song | Renderer CPU per frame, mean / p99 | GPU per frame |
| --------- | ---------------------------------- | ------------- |
| Kettle | 0.063 / 0.125 ms | 0.13 ms |
| Kettle, Sustain theme (lines blurred by distance) | 0.075 / 0.140 ms | 0.41 ms |
| The Steps (long glowing words) | 0.065 / 0.145 ms | 0.18 ms |
| Kettle, stage layout | 0.049 / 0.100 ms | 0.07 ms |

At 240 Hz that is about 1.5% of a core and 3 to 10% of the GPU. A line costs about 1 ms more on the
frame it is rasterized, as it scrolls into view. In Better Lyrics on YouTube Music, counting the whole
page with the video playing, the main thread was 13 to 14% busy against 40 to 45% for
`@braccato/core` 1.21.6, Chrome's renderer process used 32 to 34% of a core against 70 to 77%, and
its GPU process 38 to 39% against 51%.

### Benchmarks and profiles

`pnpm bench:scroll` profiles a 120-line song with timed words, translation and romanization in
headless Chrome. It follows ten automatic line changes at 600 ms per line, then scrolls 120
frames down and back up at 64 CSS pixels per frame. Set `STEP_MS=2000` to try a slower song.
Pass a saved package directory as for `bench:layout`, or set `RUNS` (default 3) and `CHROME_PATH`.

- `gap` is the longest wait between animation callbacks in ms. `slow` counts waits above 25 ms.
- `p99` reports the 99th percentile of renderer CPU time per frame. `overBudget` counts renderer
  frames over 4.17 ms. These exclude browser compositing and idle work.
- `cpu`, `prepare`, `raster` and `idle` total the renderer's frame time, its preparation and
  rasterization phases, and the time in idle callbacks respectively. `idleMax` is the longest
  idle callback. All times are in ms.
- `peakMiB` is peak texture memory for lyric lines. `growths` counts increases in that peak.

`pnpm bench:layout` measures a 100-line word-timed song in headless Chrome, including the opening
slide, adding a translation and romanization, expanding and shrinking the panel, expanding again
mid-song and adding timed romanization. Set `LINES`, `RUNS` (default 3) or `CHROME_PATH` to vary the
workload or browser. To compare builds, save the package's `js/` and `pkg/` together and pass their
parent directory to `pnpm bench:layout`.

Each row reports the median and range over the first 800 ms of each change.

- `sync` measures the host call, `maxCPU` the slowest renderer frame and `maxIdle` the slowest
  idle callback on builds that report it.
- `overBudget` counts animation intervals where the renderer alone spent more than 4.17 ms
  in a frame, the entire budget at 240 Hz. Idle work, the rest of the page and the GPU also
  need time, so zero here does not guarantee 240 fps.
- `worstGap` measures the longest wait between animation callbacks and `fps` counts them per second.
- `firstDraw` measures time to the first frame with lyric quads. `firstVisible` also waits for the
  first word's box to enter the viewport.

Headless Chrome uses software WebGL. Compare the same machine and browser under similar load.
Use a high refresh display to check actual presentation. The benchmark also verifies that all
timed romanization words eventually reach the DOM, including offscreen rows.

`pnpm bench` (`tooling/bench.ts`) plays demo songs on the compare page in a real Chrome, one
renderer at a time, and reports for each scenario the median and range over several runs:

- each frame's CPU time in the renderer, as percentiles and split by phase (preparing, updating
  clock and scroll, rasterizing, painting quads, moving riders, submitting to the GPU), and its GPU
  time;
- the page's main thread (busy, script, layout, style) and Chrome's renderer and GPU processes, in
  milliseconds per second, which compare this renderer with `@braccato/core` (`--renderers rs,dom`).

`--save before.json`, then `--baseline before.json` after a change, prints each number's change and
marks the ones within the runs' noise. `--profile` adds a run per scenario under Chrome's sampling
profiler, writes a `.cpuprofile` for DevTools' Performance panel to `.bench/`, and prints the
functions with the most time; build with `pnpm -C packages/core-rs build:profiling` first so Rust
functions have names. `pnpm bench --help` lists the options.

The numbers come from `renderer.setProfiling(true)`, after which `renderer.takeProfile()` returns
every frame's phase times and `renderer.stats()` running averages.

## Build and test

Needs a Rust toolchain with the `wasm32-unknown-unknown` target, clippy and rustfmt, and `wasm-pack`.
Without them every step prints a notice and skips, so `pnpm build`, `pnpm lint` and `pnpm test` still
pass for the rest of the workspace. CI and the release workflow install them and set
`BRACCATO_REQUIRE_RUST`, which makes a missing toolchain fail instead, so the package is never
published without its wasm.

The wasm is built with WebAssembly SIMD (`.cargo/config.toml`), which Chrome 91, Firefox 89 and
Safari 16.4 run.

```bash
pnpm -C packages/core-rs build             # wasm-pack into pkg/
pnpm -C packages/core-rs build:profiling   # the same, with function names for CPU profiles
pnpm -C packages/core-rs lint              # cargo fmt --check, clippy with warnings as errors
pnpm -C packages/core-rs test              # cargo test: song building, timing, scroll, stage, clock, easing, line pages
```

`demo/compare.html`, on the dev server only (`pnpm -C demo dev`), puts this renderer next to
`@braccato/core` on one clock. Its URL holds the
whole state (`?song=kettle&t=10.6&layout=stage&mode=split`), so a moment can be screenshotted
again and compared.

## Differences from the 1.x DOM renderer

- See [Theming](#theming) for the styles the canvas reads and replacements for state selectors.
- Image highlights are drawn into the canvas, which is standard dynamic range: an HDR image shows
  its SDR rendition.
- On Firefox, core centres the sung line about 3% of the view higher than it does on Chrome (its
  line measurement differs there); this renderer centres it as core does on Chrome, in both.
- Checked in Chrome and Firefox; Safari has not been screenshotted.
