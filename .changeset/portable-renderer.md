---
"@braccato/core": minor
---

Shape, wrap and draw lyrics in Rust with a shared wgpu pipeline. Render offscreen without a browser, supply font bytes or a lazy web font catalog, and use the web transcript for keyboard navigation and assistive technology. The native renderer supports scrolling, stage and picture-in-picture layouts with SDR or floating-point HDR output. Pass compiled theme rules directly to both hosts.

Themes can also set per-singer colors and alignment, responsive type sizes, empty-state typography, timed word opacity, stacked text shadows and separate timing for filter and opacity changes. The offscreen example accepts `--page-width` for viewport-relative lengths.

Add layered linear and elliptical gradients behind the scrollable panel or current line and adjust line margins independently of padding.

Choose separate ring arc and track colors, stroke width, gap and playback timing. Text notes support a glow at the peak of the beat and an optional symbol for blank rows.

Stage layouts can draw inset lyric plates with rounded or squircle corners and hide them in portrait PiP.

Set independent timing for hover and browsing, outline the sung row while browsing and set a top margin on scrolling rows.

Apply multi-stop vertical alpha masks in the canvas pass without a separate render target.
