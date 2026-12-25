---
"@braccato/core": minor
---

Playback takes far less work from the GPU and the CPU. Only the lines that the song moves are worked out and painted, and nothing is drawn while everything stands still. They get a small canvas of their own that follows them, so the browser puts together less of the window for each frame. Glyph shapes are cut from their outlines with SIMD and shared between lines, and small glows are drawn in one pass.

While lyrics scroll, the view can now have up to four `.brs-canvas` elements instead of two. A theme or page that styles the canvas should style all of them, not the first one alone.
