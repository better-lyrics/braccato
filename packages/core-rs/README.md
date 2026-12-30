# @braccato/core 2

Braccato shapes and animates lyrics in Rust. The web package prefers WebGPU and falls back to WebGL2.
Native applications can render a frame to a GPU texture without opening a window.

## Live media paint

With the matching `@braccato/theme-compiler`, reference video colors directly in a lyric theme. Each missing video channel falls back to its matching album color, then white. Brightness defaults to 1.

```css
@lyrics {
  line:active { color: video.primary; }
  word { glow { color: video.secondary; opacity: video.brightness; } }
}
```

A browser view can use `var(--blyrics-video-primary, white)` in the program's active or inactive lyric color, glow color and long glow color. The other channels are `secondary` and `dominant`. Glow opacity accepts `var(--blyrics-video-brightness, 1)`. Supply these as whole property values. Use the fallback to reference an album color supplied by the host.

For WebGPU, pass `{ palette: true }` to `createBackground(load.acquireBackground, canvas, options)`. Add `render: false` for a palette without a visible background. Use one producer per shared device. Pass a video or cover to `setSource` and call `destroy()` on disposal. The producer shares three colors and 90th-percentile brightness with all lyric surfaces on the device. Sampling, temporal blending and auto-dimming stay on the GPU. Queue notifications only signal redraws.

Artwork and video default to full opacity and 50% linear brightness before auto-dimming. Use `overrides` to apply numeric and boolean theme settings after a preset. The background is painted 30 times a second, or on every refresh with fewer than 8 rounds of blur or a speed above 1. Set `backgroundFrameRate` for another rate (zero follows the display). It also takes in the cover no more often than that. Set `videoFrameRate` and `mediaFrameRate` independently for fewer frames in the background or the palette (zero sets no limit of their own). While the background moves, the palette follows on the refreshes between two paints. `videoColorResponse`, `mediaColorResponse` and `videoBrightnessTransition` are in milliseconds. Zero disables the corresponding blend. Lyric colors default to a 100 ms time constant in OKLab. Set `mediaColorStability` (0–100, default 15) to favor the previous accent when scores are close. Set both lyric controls to zero for immediate selection. `mediaSceneCut` defaults to true and resets the blend and stability on large changes. The palette reads a 64×36 grid of the same video samples as the background, before they are smoothed over time. An explicit `videoBrightnessSampleSize` selects a square grid. The theme compiler emits these keys with a `blyrics-shader-` prefix and string values. Hosts decide whether to enable the background and HDR.

Set `overrides.audioResponsive` and pass a synchronous `beat(now)` callback to `createBackground` for reactive motion. Return a pulse from 0 to 1 at the supplied animation timestamp in milliseconds, or `{ speed, zoom }` with one for each. The renderer applies speed and centered zoom in the existing draw pass. The zoom eases in and out, and speed glides to a stop and back when the player pauses and resumes. Paused and reduced-motion frames skip the callback. The host owns audio analysis, the beat threshold and browse-page placement.

Views without a shared WebGPU device use the theme fallback. Hosts can supply album colors for those views. Video pixels, swatches and brightness are never sent through the JavaScript or Wasm theme APIs.

A host may serve `dist/background.js` as a separate browser module. After loading core, call `await createBackground(load.acquireBackground, canvas, options)` from that module, then `setSource(imageOrVideo)`. Call `destroy()` when the background unmounts. Each WebGPU surface owns its attachments and shares the compatible device in that Wasm instance. Separate browser worlds and WebGL contexts can share album colors through the host.

A new source blends in over the picture on screen for `kawarpTransitionDuration` (1000 ms), as does another file in the same video element. A seek blends over `videoColorResponse`. Clearing the source with `setSource(null)` hides the canvas, so go straight from one source to the next. `setOverrides(overrides)` applies other settings to the canvas there is; only the size of the samples needs a new one.

When WebGPU or external video textures are unavailable, serve `dist/background-gl.js` beside `dist/background.js`. Import `createWebGLBackground` from the former and call `createWebGLBackground(canvas, options)` on a fresh canvas. It accepts the same settings, overrides, beat callback and source changes. WebGL2 draws in SDR and keeps dimming, blur and motion on the GPU. It cannot provide the shared lyric palette.

The two surfaces normally schedule independently. For profiling, pass `batch: true` to `createBackground` to let the common WebGPU lyric pass submit a ready background command buffer alongside its own. Either surface can continue presenting on its own. A hidden document cancels frame and idle callbacks until it is visible again. Visibility follows each renderer’s own document, so a Picture-in-Picture window can keep playing. Where it can, it takes in a cover frame on a refresh that doesn’t paint, so that no refresh has all of the work. The background limits queued work to four unconfirmed submissions and waits for a completion before drawing again when full.

## Use as a native Rust crate

From this directory in a Braccato checkout, run `sh scripts/package-native.sh`. Copy
`target/braccato-core-rs.tar.gz` to your application's root and unpack it there with
`tar -xzf braccato-core-rs.tar.gz`. Add this entry under `[dependencies]` in the application's
`Cargo.toml`.

```toml
braccato-core-rs = { path = "braccato-core-rs" }
```

The archive includes the private `lyrics-values` crate, shaders, fonts and licenses. Keep the
extracted directory together. Cargo resolves the remaining Rust dependencies from its cache or
crates.io. Native builds need no Node.js, npm, Wasm target or browser.

Use `braccato_core_rs::layout::native::Typesetter::bundled()` for the included font.
An app that already uses wgpu can pass its device and queue to
`braccato_core_rs::offscreen::Renderer::with_device`. Call `render_texture(seconds)`
to composite the lyrics on the GPU. Use `set_song(song)` to switch tracks while retaining
the device, fonts and theme. The Rust documentation for `with_device` includes a compositor
example.

For artwork or decoded video on the same GPU, create a
`braccato_core_rs::background::Renderer` with the same device and queue.
Pass a sampleable RGBA8 or BGRA8 unorm texture containing sRGB values to
`set_artwork` or `set_video_frame`, then call `render` on display ticks.
Pass the host's monotonic time in milliseconds as `Tick::now_ms`. Supply a pulse
from zero to one in `Tick::beat` to control speed and zoom together. Set `Tick::zoom`
for an independent zoom pulse. Leave both fields at `None` to disable beat response. Sample `texture()` beneath the transparent lyrics.
Call `invalidate()` on a video seek to discard the old frame history.

For a standalone renderer, `offscreen::Renderer::from_program` creates a device.
See [the native example](examples/render.rs) for a complete application. You can run the
commands below from the extracted directory.

## Render a PNG without a browser

From this directory, with a Rust toolchain and a wgpu adapter, run

```sh
echo '[{"words":"First light","startTimeMs":0,"durationMs":2000}]' > /tmp/lines.json
echo '{"values":{"--blyrics-font-size":"42px"}}' > /tmp/look.json
cargo run --release --example render -- /tmp/lines.json /tmp/look.json 0.75 640 360 /tmp/frame.png
```

The arguments are a Braccato lyric array, a theme, playback seconds, pixel width and height,
output path and optional font paths in fallback order. Supply TTF, OTF or WOFF2 files for the
scripts and variable axes you need. With no files the renderer uses the included Noto Sans Latin.
The CLI accepts a compiled theme program in JSON. Use the Better Lyrics theme compiler's
`--program` output to include every scope, or supply a single `ThemeProgram` with `values`,
`keyframes` and `settings`. The renderer can also import a stylesheet string. No HTML, browser
or display server is required. The host supplies font bytes and any palette overrides.

- `--mode scroll|stage|pip|pip-stage` selects scrolling lyrics, overlapping subtitles, compact
  scrolling lyrics or compact subtitles. The default is `scroll`.
- `--paused` and `--fullscreen` select theme conditions. The song supplies the sync state.
  `--reduced-motion` disables expressive motion. `--root` sets pixels per rem and defaults to 10.
- `--stage-scale` sets the PiP subtitle multiplier. Without an explicit value the CLI estimates
  it for a 1920 × 1080 screen with 16∶9 video. Web hosts supply the actual scale.
- `--hdr` selects HDR theme rules and requires an `.rgba16f` output file and a GPU supporting a blendable, filterable float
  target. Each row contains width × 8 bytes with no padding. Each pixel contains four little-endian
  half floats in RGBA order, premultiplied, in extended sRGB. Values above 1 are preserved.
  SDR output is a straight-alpha PNG.

```sh
cargo run --release --example render -- /tmp/lines.json /tmp/look.json 0.75 640 360 /tmp/stage.rgba16f --mode stage --hdr
```

Use `offscreen::Renderer::from_program` to retain the program across resizes. Reuse the renderer
and call `render(seconds)` in any order. Stage transitions follow the song timeline. Access
`texture()` and `device_queue()` to composite on the GPU, or call `readback()` for tightly
packed premultiplied pixels. After changing `set_hdr`, render once before reading the new target.
Interactive browsing, pointer hover and accessibility belong to the host.

In a web view, pass `setTheme(pageCss, {rules, sync, playing, host})`. Each rule contains
conditions, values, settings and keyframe tracks. The host provides the mode, root size,
fullscreen state, and optionally the floating stage's scale and the smallest font size it may reach. The renderer reads these inputs directly. Page
stylesheets can style the host, and font declarations can provide assets to the loader.
Calling `setTheme(css)` explicitly imports rules from that string. It does not consult the
document cascade.

## Use

Use a secure context for WebGPU. If WebGPU is unavailable or cannot recover after device loss,
the renderer tries WebGL2. This compatibility mode can increase CPU and GPU use.
The default Wasm passes WGSL directly to WebGPU. The separate WebGL2 module loads on demand
and uses Naga IR built from the same shaders. Keep `pkg/webgl/braccato_gl.js` and
`pkg/webgl/braccato_gl_bg.wasm` together. Hosts that copy assets can pass the absolute URL of that
JavaScript file as the third argument to `load` or `loadSync`. A switch replaces the canvas
and the underlying renderer, so read the current `.renderer` from the view after a switch.

Keep `pkg/dictionaries/` alongside the Wasm modules. The renderer loads the ICU4X dictionaries for Han and Hiragana (shared), Thai, Lao, Khmer and Myanmar in parallel with fonts as those scripts appear. Hangul alone uses no dictionary. Hosts that relocate the files can supply `dictionaryUrl: name => new URL(name + ".bin", base).href` in the font options. When any required dictionary is unavailable, the affected paragraph uses Parley’s dictionary-free breaks until all its files load. Native builds still include the dictionaries.

Read `renderer.backend` for `"webgpu"`, `"webgl2"`, or `null` while disconnected.
The mount emits `braccato:backend` with `event.detail.backend` when a device becomes ready.
Listen on the mount for `braccato:error` with `event.detail.phase === "gpu"` to show a message
if the browser cannot provide a device. The renderer retries after device loss.

### As 1.x's renderer

The package's main export has 1.x's renderer interface, so a consumer written against 1.x upgrades
by loading the wasm first:

```js
import { createLyricsRenderer, injectTranslation, load } from "@braccato/core";

await load(undefined, { fonts: [{ url: "/fonts/primary.woff2" }] });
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
  the transcript’s, so their `dataset` is the host's to use.
- Decorations are hung on a line with this module's `inject*`, not written into the element, and
  are applied together on the next frame, sliding the lines they move.
- `setTheme` always returns false: the renderer keeps the lyrics and rebuilds them itself.
- `covers(area)` says whether lyrics may show in an area of the window, given like a `DOMRect`. It is
  for things a host keeps over the lyrics, like a panel with a `backdrop-filter`, which it can drop
  while there is nothing to blur.
- Near the end of a song, call `const cancel = view.prepareLyrics(nextLyrics, language)` to decode
  and shape the next song in idle slices. Keep the array and its contents unchanged and pass that
  same array to `setLyrics` when playback switches. Call `cancel()` if the queue changes. Another
  preparation, setting lyrics or clearing the view also ends the job. Playback never waits for it.
- Pass `slide: true` to `setLyrics` when switching songs in a scrolling view. The visible words
  finish animating as the next song moves up with them. The new clock starts immediately.
  Leave a visible `.blyrics-footer` in the container to slide out with the old song. It becomes
  inert during the slide and is removed at the end. A delayed frame advances the slide by at most
  1/30 second, so a stall can extend the slide without delaying playback.
  The default is 800 ms with `cubic-bezier(0.77, 0, 0.18, 1)`.
  Set `@lyrics { scroll { song-switch { duration: 940ms; easing: linear; } } }` to change
  only the slide. Use `song-switch { enabled: false; }` or a zero duration to skip it.
  Reduced motion and `scroll { enabled: false; }` also disable the slide.
- Lyrics given with the `songKey` of the song on screen are swapped in: lines the two share keep their
  elements, state and decorations, a changed line is rebuilt in its old element, the line in view
  holds still and the others slide. A line keeps what was hung on it only while it is the same lyric:
  one retimed keeps it, one whose words or own decorations changed starts bare.
- A view can live in another window (Document Picture-in-Picture): it draws on that window's frames
  and uses the configured font catalog.

### As a custom element

```html
<audio id="player" src="song.mp3"></audio>
<braccato-lyrics source="#player"></braccato-lyrics>

<script type="module">
  import { defineLyricsElement, load } from "@braccato/core/element";

  await load(undefined, { fonts: [{ url: "/fonts/primary.woff2" }] });
  defineLyricsElement(); // or defineLyricsElement("my-lyrics")
  document.querySelector("braccato-lyrics").lyrics = lyricsArray;
</script>
```

The element takes the same `Lyric[]` as `@braccato/core` and keeps most of its surface:

| Property        | Notes |
| --------------- | ----- |
| `lyrics`        | `Lyric[]`. Writing it builds the view. |
| `lyricsOptions` | `{ noLyrics?, language?, songwriters?, songKey?, slide? }`, read by the next `lyrics` write. |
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
`braccato:scroll-state`, `braccato:stage-layout`, `braccato:backend` and `braccato:error`. A line click's `timeS` is the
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
accessible transcript carries line text, timing targets and language metadata. Focus a synced
line and press Enter or Space to seek. The canvas has no native text selection.

See [Expressive lyrics](EXPRESSIVE.md) for playback keyframes, TTML cues, fonts and variable weights.

## Theming

Set renderer properties on `.blyrics-container`. The web adapter reads those inputs when
the theme changes. Line and word selectors do not control the glyphs.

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

The program supplies the shadows, box, past opacity, resting pose, browsing opacity and
distance lists. Use a separate program for a stage view that needs a different look.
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

Both default to zero. Stage layouts disable the edge fade to keep the lowest line legible.
They also leave out the panel: its background, border, shadow, spacing and backdrop. Styles a page
sets on its own mount with a more specific selector still apply.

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


```

Letter motion comes from the theme’s keyframes and formulas. Without a letter animation,
the renderer can draw a run together. See [combined theme inputs](EXPRESSIVE.md#combined-theme-inputs)
for letter position and sweep timing. The word wobble has separate controls.

```css
.blyrics-container {
  /* word (the default) or syllable: each syllable wobbles on its own, about its own centre */
  --blyrics-word-wobble-scope: syllable;
  /* the wobble lasts --blyrics-wobble-duration plus this many times the syllable's duration */
  --blyrics-word-wobble-duration-ratio: 0.5;
  /* any easing can be a linear() curve, such as a spring */
  --blyrics-word-wobble-easing: linear(0, 0.6 20%, 1.08 40%, 0.98 65%, 1);
}

.blyrics-container {
  /* the box behind romanization; transparent for none */
  --blyrics-romanized-bg-color: transparent;
  --blyrics-romanized-padding: 0;
}
```

### Translation and romanization entry

Translations and romanizations slide in independently as they arrive. Adding a translation
leaves a romanization that's already visible in place. To show both immediately, set
`--blyrics-animate-decoration-entry: 0` on `.blyrics-container`. The default is `1`.
Reduced motion always skips the slide.

## How it works

Parley shapes the text, resolves bidirectional runs and wraps each row before animation.
Rust associates visual clusters with timed byte ranges and keeps the breaks stable through
weight and width changes. The web adapter projects the resulting heights onto a transcript
with one focus target per synced line. Host geometry supplies the viewport and scroll offset.

Swash provides glyph outlines and masks. The wgpu renderer paints outlines into cached line
textures, patches changed weights and reuses blur regions. The native and web adapters share
the shaders, animation evaluation, layout and texture compositor.
See [Font weight quality](EXPRESSIVE.md#font-weight-quality).

Every frame, Rust works out each visible line's state from the lyric clock: its scale, how far the
sweep has got, the glow's radius, the wobble and any letter transforms. It writes one quad per letter or
word, placed on its line's spot in the pages, and draws them all with one instanced call. The
fragment shader mixes the inactive and lit colours across the sweep's edge.

Glows, the instrumental note's glow and blurred lines are real Gaussian blurs of what is lit (the
letters behind the sweep, the filled part of the note), made on the GPU. What is to be
blurred is drawn with the same quads into an atlas, scaled down so its standard deviation spans 1.5
to 3 texels and reading the matching mip level, blurred across and then down with an instanced pass
each, and drawn back onto the canvas as one quad among the rest. The atlas retains regions with
the same placement, source masks, local quads and kernel. An instanced clear lets changed regions
share the atlas with those cached results. A frame with unchanged instances, textures and viewport
skips the draw.

During a run of small changes in a scrolling web view, the rows that move get a shorter
canvas of their own, and two more keep the lyrics above and below them. The full canvas
then only shows what the page paints on it, such as a background. A glide returns to it.
Stage views can omit transparent space above the lyrics. Both keep the original CSS
box and the full viewport coordinates for fades and hit testing. Use `snapshot()` for
a copy of the full image. Accessing the live `canvas` restores a single full-size
bitmap for the rest of that renderer's lifetime. Native output keeps its full size.

The shaders are written in WGSL and validated at build time by naga. The renderer
generates the smaller texture levels on demand for blur jobs.

| File | What it holds |
| ---- | ------------- |
| `src/model.rs` | The `Lyric` input shapes |
| `src/song.rs` | Lyrics into lines, rows, word groups and timed parts (core's rules) |
| `src/layout.rs`, `src/style.rs` | Rust line geometry and web host styles |
| `src/raster.rs` | Packing glyphs and icons into line textures |
| `src/paint.rs` | What every line looks like at a given moment, as quads |
| `src/scroll.rs` | Autoscroll targets and the per-line glide |
| `src/stage.rs` | The stage layout's roles and motion |
| `src/clock.rs` | Smoothing the media clock between reports |
| `src/shaders/*.wgsl` | The page, quad and blur shaders, in WGSL |
| `build.rs` | Validates the WGSL with naga |
| `src/gpu.rs`, `src/gpu/webgpu.rs` | Instance buffers, the line pages and their allocator, the blur atlas |
| `src/gpu/webgpu/pipelines.rs`, `web/pipelines.ts` | The pipelines, and compiling them without holding up a frame |
| `src/renderer.rs` | The view: state, a frame, events |
| `src/profile.rs` | Per-frame timings by phase, for `takeProfile()` and `pnpm bench` |
| `src/lib.rs` | The `Renderer` exported to JavaScript, and its event wiring |
| `web/renderer.ts`, `web/element.ts` | The browser adapter and custom element, compiled into `js/` |

## Benchmarks and profiles

Use `pnpm bench --headless` for offscreen checks. The Linux headless configuration uses software
rendering. To measure hardware, check the active adapter and run on an isolated display. Collect
live playback separately with profiling disabled. GPU timing spans the first render pass through
the canvas in the main submission. Separate uploads and early flushes fall outside that interval.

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

Compare the same machine and browser under similar load.
Use a high refresh display to check actual presentation. The benchmark also verifies that all
timed romanization words become available to the host, including offscreen rows.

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

From the workspace root, run `BRACCATO_FORCE_WEBGL=1 pnpm exec tsx tooling/browser/held-lines.ts`
to exercise the WebGL2 fallback in Chrome. Run `pnpm exec tsx tooling/browser/device-recovery.ts`
with both backends available to check recovery and the final error when neither works.

`demo/compare.html`, on the dev server only (`pnpm -C demo dev`), puts this renderer next to
`@braccato/core` on one clock. Its URL holds the
whole state (`?song=kettle&t=10.6&layout=stage&mode=split`), so a moment can be screenshotted
again and compared.
