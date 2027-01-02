# @braccato/core

## 2.0.0-beta.51

### Patch Changes

- 4f23f51: Reduce memory use for lyrics and animated artwork, especially when several views are open. Cleared views and old animated covers release their GPU caches after a short pause.

## 2.0.0-beta.50

### Patch Changes

- 66e6dd7: Lyrics and translations keep a final dash, ellipsis or closing quote with the preceding word when they fit together.

## 2.0.0-beta.49

### Patch Changes

- f7e6234: Song switches now ease in and out over 0.8 seconds by default. The outgoing footer slides away with its lyrics, and the slide stays visible even when a busy player delays the first frames. Lyrics appear in a system font if the next font download or graphics device startup is slow.

## 2.0.0-beta.48

### Patch Changes

- 6afbbbe: Instrumental dots stay sharp as they scale and pulse, without changing the line height or spacing.
- 6afbbbe: Keep the scale set on instrumental icons before and after a break so the dots no longer jump in size when their pulse starts or stops.

## 2.0.0-beta.47

### Patch Changes

- 363d167: Native Rust apps can render lyrics on their own wgpu device and queue, composite the texture without copying pixels to the CPU, and switch songs while keeping the renderer and fonts.
- 363d167: Native Rust applications can use the renderer as a local Cargo dependency with its bundled fonts, shaders and private theme values crate. No JavaScript toolchain is required.
- 363d167: Run background animation, blur preparation and frame scheduling in Rust. Native hosts can render artwork and decoded frames with wgpu. WebGPU and WebGL2 keep their existing browser entry points.
- 363d167: The browser renderer and custom element now build from TypeScript. Their JavaScript entry points and public types stay the same.

## 2.0.0-beta.46

### Minor Changes

- 6b17f02: The animated background blends whenever its picture changes: into and out of videos and animated covers, while the player is paused, after a seek, and when a player loads another file. Dimming and different artwork and video settings blend along, and motion glides to a stop on pause. A loop that starts over no longer restarts the picture.
  
  A beat now zooms the finished picture by up to 2.5% for artwork and 4% for video, up from 2%, under a steady vignette, with the same quick attack and soft release for artwork as for video. The `beat` callback may return `{ speed, zoom }` to drive the two apart. Backgrounds have a `setOverrides` method, so a host can change settings without a new canvas.

## 2.0.0-beta.45

### Minor Changes

- 6fce60e: Prepare the next song's lyrics during idle time with `view.prepareLyrics`. The current song keeps playing while the renderer decodes the next song and shapes its text. Pass `slide: true` to `setLyrics` to let the last visible words finish animating as the next song slides into view. In `@lyrics`, use `scroll { song-switch { duration: 940ms; easing: linear; } }` to customize that slide independently of line scrolling.

## 2.0.0-beta.44

### Patch Changes

- ca1cc56: Keep the visible line in place when a new version of the same song's lyrics arrives without timing. Unsynced scrolling continues from that line.

## 2.0.0-beta.43

### Patch Changes

- bba0798: Lyrics and translations keep Korean words, common measurements and short Czech, Slovak and Polish words with the text they belong to. French punctuation stays with its phrase, and lyrics preserve non-breaking spaces. The renderer still fills each line normally.

## 2.0.0-beta.42

### Patch Changes

- bf672a1: Keep the glow around sung words steady as its radius shrinks.

## 2.0.0-beta.41

### Patch Changes

- 8543fe2: Keep the active line in view when the lyrics element handles scrolling itself, including when playback starts in the middle of a song.
- 1bb2a14: Bring back the stage and Picture-in-Picture looks from before the Rust renderer: plates sized to their row, a centred end card with its source, portrait text sizes, the romanization pill, the blur between lines, and no panel background behind instrumentals.

## 2.0.0-beta.40

### Patch Changes

- 5df1ec0: Let a host supply a beat signal to animate background speed and zoom. Themes can tune artwork and video separately and opt into backgrounds on browse pages. Hosts can draw the animated background in SDR with WebGL2 when WebGPU is unavailable.

## 2.0.0-beta.39

### Minor Changes

- 4390dcb: The animated background is painted 30 times a second by default, instead of on every refresh. Themes with fewer than 8 rounds of blur or a speed above 1 keep the display's rate, because the steps would show there. Set `backgroundFrameRate`, or `framerate` in a theme's `background` block, for another rate. Zero follows the display.
  
  The background also blurs in fewer passes, and it keeps the small map of each frame of an animated cover, so the browser has to copy each frame for it only once. The maps take up to 64 MB of GPU memory.
- 4390dcb: Playback takes far less work from the GPU and the CPU. Only the lines that the song moves are worked out and painted, and nothing is drawn while everything stands still. They get a small canvas of their own that follows them, so the browser puts together less of the window for each frame. Glyph shapes are cut from their outlines with SIMD and shared between lines, and small glows are drawn in one pass.
  
  While lyrics scroll, the view can now have up to four `.brs-canvas` elements instead of two. A theme or page that styles the canvas should style all of them, not the first one alone.
- 4390dcb: `covers(area)` says whether lyrics may show in an area of the window. A host that keeps something over the lyrics, like a panel with a `backdrop-filter`, can drop the filter while there is nothing to blur.

### Patch Changes

- 4390dcb: - Letters that a theme turns or skews are no longer drawn upright.
  - Lyrics stay sharp at every panel height with display scales such as 125% and 150%.
  - A line far from view no longer stays blank after a seek.
  - A word moved with `setStart` gets new timings for its letters.
  - A word with a malformed duration, such as `end="indefinite"` in TTML, no longer stops the renderer.
  - A paused or stopped animated cover shows its last frame in the background and the lyric colors.
- 4390dcb: Starting lyrics or a background no longer freezes the page and the other canvases on it while the graphics driver compiles shaders. They are compiled in the background, and the first lyrics appear sooner.
  
  Lyrics play with WebGPU in Firefox. The background can't, because Firefox has no way to read video there, and `createBackground` now says so at once.

## 2.0.0-beta.38

### Minor Changes

- 062607c: The theme compiler accepts album and video palette tokens and suggests them in the editor. Themes can follow video colors and brightness without rebuilding lyrics. The optional background renderer shares a WebGPU device with lyrics while keeping its own refresh rate, resolution and display range. The background checks for completion less often and stops requesting frames when its queue is full. Hidden documents suspend rendering independently of visible Picture-in-Picture windows. Themes can set independent smoothing and frame rates for video backgrounds and lyric colors. WebGPU computes palettes, brightness and auto-dimming on the device, including when the host only requests lyric colors. Views without a shared GPU palette keep their theme fallback colors. The palette reuses the downsampled video before background smoothing. Perceptual accent selection, a stability margin and scene-cut detection keep lyric colors steady through small changes and responsive to cuts.
  
  Relative video colors support sRGB, linear sRGB, OKLab and OKLCH with extended highlights on HDR displays. Artwork and video backgrounds now default to full opacity and 50% brightness. Themes can adjust brightness independently of opacity. Pausing playback also stops animated artwork. HDR lyrics redraw only the moving rows during localized changes. Overlapping lines and the background can update together in one GPU submission. Still artwork shares the lyric command encoder. Backgrounds compute their warp on a grid and accept an optional frame rate for artwork and video without limiting lyric colors.

### Patch Changes

- 30d9c37: Line songwriter credits up with the lyrics again. In the scrolling view they start at the lyric inset, follow the lyric alignment and take the row padding above and below. In the stage view they stay centred with a tight 0.1em padding. Translations and romanizations sit 8px under their line, as before.

## 2.0.0-beta.37

### Minor Changes

- 31cddfb: Fade the highlight into the sung color over time without changing the sweep timing. The tint halves every 200 ms by default. Adjust it with `edge-trail-half-life`. Backing vocals and timed transliterations now follow their own sweeps, and untimed transliterations inherit the active word color while their line is sung. The instrumental note fills with the same color as sung words.

## 2.0.0-beta.36

### Minor Changes

- 85e46e9: Use extended sRGB colors for HDR and set `edge-color` inside `word highlight` to tint the moving edge independently. This replaces the beta `hdr-gain` properties. For example, use `color(srgb-linear 1.5 1.5 1.5)` for white at 1.5× reference brightness, or use `color(from album.primary srgb-linear calc(r * 1.5) calc(g * 1.5) calc(b * 1.5))` to brighten the album color. Headless renders with `--hdr` also select HDR rules.

## 2.0.0-beta.35

### Patch Changes

- cb13ea7: Compile Better Lyrics `@lyrics` blocks and get diagnostics, hover help and completions in browsers and Node.js using the same WebAssembly compiler.
  
  The renderer and compiler now share value parsing so themes use the same colors, timing and arithmetic in the editor and during playback.
  
  Bare times default to milliseconds. Use the editor fixes or migrate old seconds settings, for example `early-seconds: 0.67` becomes `early: 670ms`. In animation shorthand, put a delay before the repeat count, for example `lift 320ms 0ms 2`. Transforms resolve `rem` against the host root font size.
- cb13ea7: Highlight the failing token in lyric values and suggest corrections for misspelled inputs, units, colors and easing names. Validate easing curves and gradient stops using the renderer's shared parser.

## 2.0.0-beta.34

### Patch Changes

- 1e06687: Size the `opsz` axis of variable fonts from each row's font size in CSS px, and do it by default as browsers do. Set `--blyrics-font-optical-sizing: none` to turn it off.

## 2.0.0-beta.33

### Patch Changes

- 9feaadc: Prevent fragments of other lyrics from appearing above the songwriter credits.

## 2.0.0-beta.32

### Minor Changes

- 8ea2f24: Keep songwriter credits clear of the footer and fit the karaoke plate to the visible rows. Themes can space and highlight credits on hover, ease the lead blur, and finish upcoming filter ramps at focus activation.

## 2.0.0-beta.31

### Minor Changes

- 670031d: Animate lyric colors in OKLab, variable font axes, rotation and skew, sepia, glow, shadows, highlight sweeps and line plates. Backing vocals, translations, romanization, credits and instrumental rows now accept motion tracks too.

## 2.0.0-beta.30

### Minor Changes

- 2acfc3d: Blend between competing animation values when a clip starts, stops or changes its condition. Themes can set the handoff duration and choose which contributions stack.

## 2.0.0-beta.29

### Minor Changes

- 6dc3cc0: Animate HDR gain on individual letters, words and lines, including their glow. Themes can switch between HDR and SDR rules when the window moves to another display. Existing static gains still work.

## 2.0.0-beta.28

### Patch Changes

- 69e3888: Update the expressive lyrics guide for word-relative letter indices, formula timelines and stacking weight and width animations.

## 2.0.0-beta.27

### Minor Changes

- 6162b85: Use line, word, syllable and letter counts and indices in lyric formulas. `letter.index` now counts across the word. Use `letter.syllable-index` for the old scope, `syllable.letters` instead of `letter.count`, and `letter.duration` for an even share of the syllable. Replace `cluster.index`, `cluster.count` and `cluster.progress` with `letter.index`, `word.letters` and `letter.progress`.

## 2.0.0-beta.26

### Patch Changes

- 1372a98: Let the final letters finish their pulse and keyframe animations as the next line starts. Pausing and seeking keep the motion in sync with the song. The first line transition after loading or switching songs now eases like later transitions.

## 2.0.0-beta.25

### Minor Changes

- 9590d09: Animate weight, width and letter spacing together without changing line breaks. Theme authors can stack changes on focus and active styles, drive pulse, highlight, glow, wobble and instrumental effects with formulas, and time each letter to its highlight.

## 2.0.0-beta.24

### Minor Changes

- 115c3f3: Rust now shapes, wraps and animates lyrics across scrolling, Stage and picture-in-picture views. Themes can animate individual letters and syllables using TTML vocal cues. The wgpu renderer reuses unchanged glyphs and blurs. Across four playback benchmarks with the updated Better Lyrics host in Chrome on Intel Gen 9, CPU time per refresh fell 32–56% and GPU time per draw fell 57–69%.
  
  The renderer loads the WebGL2 fallback only when WebGPU is unavailable or cannot recover after device loss. Loading line-break dictionaries on demand reduced the gzipped WebGPU Wasm from 3.47 MB to 1.28 MB. Themes with many CSS comments no longer stall font discovery.
  
  **Migrating web hosts**
  
  - Supply a font catalog to `load` or pass font bytes to `setFonts`. Web builds no longer bundle a font. `setFonts([])` waits for fonts and falls back to the accessible transcript.
  - Ship `pkg/dictionaries/` and `pkg/webgl/`. If you move them, set `dictionaryUrl` in the font options and pass the absolute URL of `braccato_gl.js` as the third argument to `load` or `loadSync`.
  - Listen for `braccato:backend` on the mount and read `event.detail.backend` (`webgpu` or `webgl2`). A switch replaces the canvas and renderer, so read `view.renderer.backend` from the current view. A `braccato:error` with phase `gpu` means neither backend is available.

### Patch Changes

- Updated dependencies [115c3f3]
  - @braccato/types@1.2.0-beta.0

## 2.0.0-beta.23

### Patch Changes

- 93c45f0: The theme guide explains which CSS styles carry over to WebGL, how to time line effects and how to turn off the entrance animation for translations and romanizations.

## 2.0.0-beta.22

### Patch Changes

- 36b68ab: Lyrics scroll more smoothly as the next line starts. The player keeps the words already drawn when a nearby line finishes wrapping and frees space from earlier lines sooner during playback.

## 2.0.0-beta.21

### Patch Changes

- 2184d6c: Lyrics appear sooner on long songs. Translations and romanizations slide in independently, so one arriving no longer makes the other disappear. When the lyrics panel changes size, the lines glide into place around the line you were following.

## 2.0.0-beta.20

### Patch Changes

- c76d6e9: When a new song loads, themes that blur lines around the sung line now keep it sharp from the first frame. The blur, opacity and other line effects used to move into place from the previous song's last position.

## 2.0.0-beta.19

### Patch Changes

- b6825b1: Songwriter credits now brighten gradually over 0.3 seconds in scrolling lyrics and karaoke. Themes can set `--blyrics-credits-fade-duration` to a longer or shorter time, or use `0s` to skip the fade.

## 2.0.0-beta.18

### Minor Changes

- 34487d5: The distance effects can follow each line's own timing instead of the scroll. Give a list a step that is a time, such as `1s`, and it counts in that much song time: an `-after` list by the time until a line starts, a `-before` list by the time since the line stopped being sung. A line ahead then eases into the sung line's look as its start nears, rather than taking it the moment autoscroll reaches for it. Each list takes the first step set out of its own (`--blyrics-line-blur-after-step`), its effect's (`--blyrics-line-blur-step`) and every list's (`--blyrics-line-effects-step`), and `none` counts lines, so one theme can fade by line and blur by time. Without a step the lists count lines, as before. A step of `lines` with a time, such as `lines 1s`, counts lines until counting time would put a line nearer: the next line keeps its value one line away until it is a second from starting, then eases into the sung line's look by time. A list can also take an easing (a keyword, `cubic-bezier()` or `linear()`) from `--blyrics-line-blur-after-easing`, `--blyrics-line-blur-easing` or `--blyrics-line-effects-easing`, in the same order. It runs from each value to the next in the order the song reaches them, and without one values change at a steady rate.
  
  A new `--blyrics-line-scale` list, with `-before` and `-after` versions, sets the scale a line rests at while it is not sung, in place of `--blyrics-scale`, by lines or by time in the same way. The sung line still grows to `--blyrics-active-scale`.

## 2.0.0-beta.17

### Minor Changes

- d1ac0a7: Each frame costs the CPU and the GPU less:
  
  - A frame that would draw what the canvas already shows is skipped, and the blur atlas is only drawn again when what it blurs changes. Lines that are not moving are no longer painted again every frame, and the player's time is read a few times a second between the events that change it, rather than on every frame.
  - A frame makes only the WebGL calls that change something, and uploads its quads in one go.
  - The blur takes fewer steps per pixel, which makes themes that blur many lines, such as Sustain, much cheaper on the GPU.
  
  `--blyrics-fade-top` and `--blyrics-fade-bottom` (or `--blyrics-fade` for both) fade the lyrics out towards the view's top and bottom edges, over a length or a percentage of the view's height. A page that faded the lyrics with a `mask-image` over the view can set these instead: a mask has the browser draw everything under it again on every frame the lyrics move.

## 2.0.0-beta.16

### Patch Changes

- c12dadb: Unsynced lyrics no longer drift while the host shows its loader, as in 1.x. Better Lyrics shows a provider's unsynced lyrics under its "Still searching for synced lyrics" loader, with the lyrics slid down beneath it, and the drift carried the loader out of view and left the lyrics cut off at an invisible line near the top of the panel. The drift starts once the loader goes.

## 2.0.0-beta.15

### Patch Changes

- c74aafe: A line that autoscroll followed together with the next one, such as one whose background vocals run past the next line's start, now eases to its `-before` values once its words end, instead of keeping the sung line's distance effects until autoscroll moves on again.

## 2.0.0-beta.14

### Patch Changes

- cfc6f5c: A line keeps the sung line's distance effects while it is still sung, until its words end or the next line starts, whichever is later. The effects followed the autoscroll, which runs `--blyrics-scroll-timing-offset` ahead of the audio, so a theme that hides sung lines with `--blyrics-line-opacity-before: 1 0` hid the last half second of every line while it was still being sung. The scroll and the lines still to come keep their timing, and once the line is over it eases to its `-before` values over the active line's glide.

## 2.0.0-beta.13

### Patch Changes

- a7c5568: The lines are drawn above anything a page puts behind them in the lyrics container's `::before` or `::after`. The DOM renderer's `lyrics.css` gives `.blyrics-container` `z-index: 1`, the same as the canvas, and the container comes after the canvas, so a backdrop at `z-index: -1` inside it, such as Better Lyrics' album-art backdrop in a narrow window, covered the lines. The container now always stacks under the canvas.

## 2.0.0-beta.12

### Minor Changes

- 60ee4b4: Themes get a few more built-in looks for what they did with `.blyrics--active` and keyframes:
  
  - **Line box:** `--blyrics-line-active-bg-color` and `--blyrics-line-active-border-color` are what a line's box eases to while it is sung. The hovered look still wins while the pointer is on the line.
  - **Translations and romanizations:** `--blyrics-translated-active-color` and `--blyrics-romanized-active-color` are what they ease to while their line is sung. The romanization's falls back to the translation's.
  - **Instrumental icon:** `--blyrics-instrumental-pulse-opacity` makes the icon breathe in opacity with its pulse, and `--blyrics-instrumental-idle-opacity` dims or hides it while its break is not playing.
  
  All of them are unset by default, which keeps today's look. The note's fill also fades in as its break starts again, over `--blyrics-instrumental-fill-fade-duration` (150ms) with `--blyrics-instrumental-fill-fade-easing`, as it did in `@braccato/core` 1.x.

### Patch Changes

- 9e5dca2: Autoscroll reads the theme's line-scroll settings again, as `@braccato/core` 1.x did. These are `blyrics-line-scroll-duration` and its `-above-`, `-active-` and `-below-` versions, `blyrics-line-scroll-timing-function`, and `blyrics-line-scroll-start-easing` and its side versions. A theme can change how long each line's glide takes and how it eases, or give every side one duration so the lines move together instead of spreading apart. Until now the renderer ignored these settings and always used the default timings. A theme's distance effects, such as blurring the lines still to come, now move with the sung line's glide, over its duration and with its easing. Before, they took a fixed 750ms, a little shorter than the default glide.
- bcbf8da: More of a theme's stylesheet carries over from the DOM renderer:
  
  - **Romanization box:** a theme that removes the box with `background: none` no longer gets the default box back. A background colour the theme gives it fills it.
  - **Alignment:** lines follow the theme's `text-align` at any specificity, and scale about the side they are aligned to, so centred themes no longer shrink lines toward the left.
  - **Translations and romanizations:** their `opacity` is drawn, so a theme option that hides translations works again. A romanization keeps its own colour instead of taking the translation's.
  - **Spacing:** padding and margins a theme sets on lines and translations apply as they did in `@braccato/core` 1.x.
  - **Instrumental note:** a `.blyrics--instrumental-icon` rule sizes the note. A rule that hid the DOM renderer's icon, to draw its own in its place, doesn't hide the note.
  - **Glow colour:** a glow colour a theme sets on a word's `::after`, which is how most themes keep the glow to held words, now applies.
  - **Credits:** they can change colour when they take the focus.
  - **Cursor:** the line being sung shows the default cursor rather than the pointer.

## 2.0.0-beta.11

### Patch Changes

- f49c75f: Lyrics swapped into the song on screen no longer carry a translation or romanization onto a line it was not made for. A line whose words changed in the swap, or a different line paired into its place, used to keep what the host had hung on the line before it, so an English line could show the romanization and translation of the Korean line it replaced. As in 1.x, a line keeps what was hung on it only when it is the same lyric, such as one that was only retimed.

## 2.0.0-beta.10

### Patch Changes

- aa95583: Romanizations keep their spaces as written, so the two spaces between the words of a line stay two. The renderer drew them that way already, but measured the pill around the text as the page laid it out, with each run of spaces collapsed to one, so the end of a romanization with double spaces was cut off at the pill's edge. Other text the renderer draws untimed, such as translations, now collapses its spaces as the page does, so it is no longer cut off the same way either.

## 2.0.0-beta.9

### Patch Changes

- 1dc3c09: `<braccato-lyrics>` works as 1.x's element did in a few more places:
  
  - The element can be its own scroller (`overflow-y: auto` and a height on it). The canvas used to draw every line where the top of the scroll put it while autoscroll moved the element's scroll position.
  - Properties written before the element is defined, as a page that imports it lazily writes them, now reach the renderer. They used to be kept as plain properties on the element, and the lyrics never showed.
  - `@braccato/core/element` has types, with the `detail` of each event it dispatches.
  
  A line click's `timeS`, and `Renderer.timing()`, are now times to the microsecond. They used to carry the noise of the 32-bit times underneath, such as 1.9999999940395354 for a line at 2s, and a seek to that time could land just before the line. A click's time is never so early that seeking there misses the line. `Renderer.timingOffsets()` answers how far ahead of the player the theme lights word-synced and line-synced lines, so a host can trim that lead without reading the theme's CSS.

## 2.0.0-beta.8

### Patch Changes

- 5df8da5: The scroll position is read with its fraction. Chrome keeps scroll positions on whole device pixels, so at a device pixel ratio of 1.25 or 1.5 the scroller sits at positions such as 100.8 px. The renderer read those as whole numbers, so its lines and the page's layout could disagree by up to 0.8 px. A glide planned while the canvas moved with the page could then start with a small jump.

## 2.0.0-beta.7

### Patch Changes

- 30d35e2: Scrolls start smoothly again:
  
  - A line that comes within a screen of the view as a scroll starts is no longer drawn on that same frame, which could take 8 to 15 ms and drop frames just as the lines began to glide. Drawing a line is also much quicker, because its canvas is now kept in memory, where Chrome copies it to the GPU in well under a millisecond.
  - The sung line no longer rises by a pixel just before the others start to move. Lines at rest still sit on whole device pixels, but each glide now starts exactly where its line was drawn and ends on a whole pixel. A line is no longer pulled to the nearest pixel while it moves.

## 2.0.0-beta.6

### Minor Changes

- 412b059: Themes can draw boxes behind lines and change text shadows with a line's state:
  
  - `--blyrics-line-bg-color` fills a box behind a line, and `--blyrics-line-border-color` with `--blyrics-line-border-width` (1px) draws a border inside its edge. The box covers the line's whole box, padding included, with the line's own `border-radius`, where the DOM renderer painted a line's `background`. It is set per line, so a selector such as `[data-layout="stage"] > .blyrics--line` scopes it. `--blyrics-line-hover-bg-color` and `--blyrics-line-hover-border-color` are what the hovered line's box eases to, alongside the other hover properties.
  - `--blyrics-active-text-shadow` is the text shadow while a line is being sung, easing in and out with the line's scale transition, and `--blyrics-line-hover-text-shadow` the one while it is hovered. Like `--blyrics-text-shadow`, each is drawn once with the line, and changing between them only fades one into the other.
  - `linear()` easings continue their first and last segments before the first stop and after the last, as CSS does, instead of holding there. Hover, the line's exit and the distance effects' focus settle on their end once done, whatever the curve's last value; the line's entrance holds it, as the DOM renderer's did.
  - A colour property set to something that is not a colour now counts as unset instead of transparent.

## 2.0.0-beta.5

### Minor Changes

- ab73777: Themes get more ways to say what `:hover`, `filter`, `text-shadow`, `::before`/`::after` and per-word state rules said in the DOM renderer, so more of the theme store carries over:
  
  - `--blyrics-word-past-opacity` fades a word once it has been sung, while its line is still being sung, over the highlight's fade-out. Opacity Based Karaoke and similar themes dim sung words this way.
  - `--blyrics-line-opacity-browsing` is the opacity every line other than the sung and hovered ones eases to while the pointer is over the lyrics or a reader scrolls, over the hover's duration.
  - `--blyrics-word-rest-transform` is a pose (translations and scales) that word-synced words wait in until the sung line reaches them, then rise out of over their own duration plus `--blyrics-word-rise-extra-duration` (0.2s) with `--blyrics-word-rise-easing` (`ease`). This is the Apple Music lift.
  - `--blyrics-line-saturate` and `--blyrics-line-brightness`, with `-before` and `-after`, are distance lists like the opacity and blur ones, applied to the line's colours.
  - `--blyrics-instrumental-icon` picks what instrumental lines show: `note` (the default), `dots` (Apple Music's three dots, lit one after another in reading order over the instrumental), or a string such as `"♫"`, which fills from the bottom and glows like the note. `--blyrics-instrumental-pulse-scale` and `--blyrics-instrumental-pulse-duration` (1.5s) make it swell and settle once a period while the instrumental plays.
  - `--blyrics-no-lyrics-text` replaces the host's message when there are no lyrics, and `--blyrics-no-lyrics-icon` draws a string above it in a `.blyrics-no-lyrics-icon` element, 4em by default, which the theme can size.
  - `--blyrics-line-hover-color` is the inactive colour the hovered line's words ease to, alongside the other hover properties.
  - `blyrics-letter-wave = long;` waves only held words, and `blyrics-long-word-max-letters = 8;` keeps words longer than 8 letters from counting as held. On held words, `--blyrics-letter-wave-spread` moves letters out from the word's centre at their crest, and `--blyrics-letter-wave-glow` brightens each letter's glow as its crest passes.
  - `--blyrics-word-wobble-scope: syllable` wobbles each syllable on its own, and `--blyrics-word-wobble-duration-ratio` lengthens the wobble by a share of the syllable's duration.
  - Every easing property accepts CSS `linear()`, so spring curves can be written directly. It used to fall back to `ease`.
  - `--blyrics-romanized-bg-color` sets the box behind romanization; `transparent` draws none. A theme's own `padding` and `border-radius` on `.blyrics--romanized` now apply whatever their selector, as they did in the DOM renderer, so plain-text romanization sits flush with the line.
  - `--blyrics-text-shadow` takes `text-shadow`'s syntax on lines, words, translations and romanizations. It is drawn once into the line's texture under its text, so it costs nothing per frame, and it is static: the same whether the line is sung or hovered.
  
  A theme that sets none of them looks the same as before, with two exceptions. A `::before` or `::after` on an instrumental or no-lyrics line no longer takes up room it was never drawn in. And when a theme hides the host's no-lyrics message to show its own in a pseudo-element, which this renderer does not draw, the host's message now shows instead of nothing; `--blyrics-no-lyrics-text` puts the theme's own there.

## 2.0.0-beta.4

### Patch Changes

- a4ace62: A new song starts at its top. Before, it could scroll down and glide back when it came up: it took on the previous song's time, which `resetPlaybackClock()` and a stop at zero between songs no longer carry over, and it measured its lines where a page's slide-in transform had put them for a moment. A song put up while the view was scrolled elsewhere is now scrolled to its start at once, instead of gliding there when it plays, and unsynced lyrics drift from their top again.

## 2.0.0-beta.3

### Patch Changes

- 08fd796: Clicking a line while the lyrics glide to their next position seeks to the line shown under the mouse, rather than to the one that will be there when the glide ends. Alt-click picks the word shown there too.

## 2.0.0-beta.2

### Patch Changes

- 3aabe43: Autoscroll now pauses on a reader's first scroll, and says so, where it could miss it: when the host's scroll listener runs before the renderer's (as it does for a page's first song, and on every scroll of drifting unsynced lyrics there), and after the lyrics were laid out while playback was paused. The scroll state is also reported on every scroll again, as in 1.x, so a resume button the host hid during the pause comes back.

## 2.0.0-beta.1

### Minor Changes

- 8c9fbc8: Themes can give the line under the mouse its own look, as `:hover` rules did with the DOM renderer: `--blyrics-line-hover-opacity`, `--blyrics-line-hover-blur` and `--blyrics-line-hover-scale` replace the line's distance opacity, distance blur and scale while the pointer is on it, eased over `--blyrics-line-hover-duration` (0.2s) with `--blyrics-line-hover-easing` (`ease`). A value the theme leaves unset keeps the line as it is, so existing themes look the same. Touch input does not hover.

## 2.0.0-beta.0

### Major Changes

- b266b6e: `@braccato/core` 2.0 renders lyrics with the braccato renderer rewritten in Rust and drawn with WebGL2, in place of the DOM renderer. It shows lyrics the way 1.x does (the same wrapping, sweep, glow, wobble, letter wave, scroll glide, decorations, instrumental note, credits and stage layout) from one canvas, so a playing song costs a fraction of a millisecond of main-thread time per frame.
  
  The renderer keeps 1.x's interface: `createLyricsRenderer`, `injectTranslation`, `injectRomanization`, `removeTranslation`, `removeRomanization`, `resetPlaybackClock` and `resumeAllAutoscroll` take the same arguments, and `@braccato/core/constants`, `/text`, `/themeSettings`, `/util` and the stylesheets under `@braccato/core/styles/` are 1.x's. What breaks:
  
  - Call `load()` (or `loadSync()` with the wasm's bytes) before creating a renderer. The wasm is exported as `@braccato/core/wasm`.
  - It needs WebGL2: `setLyrics` throws where the browser has none, for example with hardware acceleration turned off.
  - Themes carry over through their `--blyrics-*` custom properties and comment settings; rules that style line elements directly have no effect, because the lines are drawn on a canvas.
  - `lines` are records over the renderer's song (`lyricElement`, `parts`, `time`, `duration`) rather than the DOM renderer's state.
  - The `<braccato-lyrics>` element from `@braccato/core/element` is the Rust renderer's, which takes the same lyrics and most of 1.x's attributes; its README lists the differences.
