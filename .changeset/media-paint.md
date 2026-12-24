---
"@braccato/core": minor
"@braccato/theme-compiler": minor
---

The theme compiler accepts album and video palette tokens and suggests them in the editor. Themes can follow video colors and brightness without rebuilding lyrics. The optional background renderer shares a WebGPU device with lyrics while keeping its own refresh rate, resolution and display range. The background checks for completion less often and stops requesting frames when its queue is full. Hidden documents suspend rendering independently of visible Picture-in-Picture windows.
