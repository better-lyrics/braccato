---
"@braccato/core": minor
---

Each frame costs the CPU and the GPU less:

- A frame that would draw what the canvas already shows is skipped, and the blur atlas is only drawn again when what it blurs changes. Lines that are not moving are no longer painted again every frame, and the player's time is read a few times a second between the events that change it, rather than on every frame.
- A frame makes only the WebGL calls that change something, and uploads its quads in one go.
- The blur takes fewer steps per pixel, which makes themes that blur many lines, such as Sustain, much cheaper on the GPU.

`--blyrics-fade-top` and `--blyrics-fade-bottom` (or `--blyrics-fade` for both) fade the lyrics out towards the view's top and bottom edges, over a length or a percentage of the view's height. A page that faded the lyrics with a `mask-image` over the view can set these instead: a mask has the browser draw everything under it again on every frame the lyrics move.
