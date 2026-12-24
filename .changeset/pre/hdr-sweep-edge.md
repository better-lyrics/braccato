---
"@braccato/core": minor
"@braccato/theme-compiler": minor
---

Use extended sRGB colors for HDR and set `edge-color` inside `word highlight` to tint the moving edge independently. This replaces the beta `hdr-gain` properties. For example, use `color(srgb-linear 1.5 1.5 1.5)` for white at 1.5× reference brightness, or use `color(from album.primary srgb-linear calc(r * 1.5) calc(g * 1.5) calc(b * 1.5))` to brighten the album color. Headless renders with `--hdr` also select HDR rules.
