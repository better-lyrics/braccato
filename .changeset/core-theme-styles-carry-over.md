---
"@braccato/core": patch
---

More of a theme's stylesheet carries over from the DOM renderer:

- **Romanization box:** a theme that removes the box with `background: none` no longer gets the default box back. A background colour the theme gives it fills it.
- **Alignment:** lines follow the theme's `text-align` at any specificity, and scale about the side they are aligned to, so centred themes no longer shrink lines toward the left.
- **Translations and romanizations:** their `opacity` is drawn, so a theme option that hides translations works again. A romanization keeps its own colour instead of taking the translation's.
- **Spacing:** padding and margins a theme sets on lines and translations apply as they did in `@braccato/core` 1.x.
- **Instrumental note:** a `.blyrics--instrumental-icon` rule sizes the note. A rule that hid the DOM renderer's icon, to draw its own in its place, doesn't hide the note.
- **Glow colour:** a glow colour a theme sets on a word's `::after`, which is how most themes keep the glow to held words, now applies.
- **Credits:** they can change colour when they take the focus.
- **Cursor:** the line being sung shows the default cursor rather than the pointer.
