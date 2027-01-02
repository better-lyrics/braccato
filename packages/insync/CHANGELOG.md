# @braccato/insync

## 0.1.3

### Patch Changes

- f124384: Import TTML a little faster. What is read, and what is refused, stays the same.

## 0.1.2

### Patch Changes

- 109c315: Read a line key from any namespace as the line's one key, and never keep or write a second one. lrc.red writes `lrc:key` beside `itunes:key`; it was kept and written back after the renumbered `itunes:key`, went stale as soon as lines moved, and readers that strip prefixes took it instead, so translations and romanizations landed on the wrong lines. A file with only `lrc:key` now maps its translations by it, and projects that already kept one drop it on their next export.

## 0.1.1

### Patch Changes

- 8f119de: Clearer README.

## 0.1.0

### Minor Changes

- de71ba3: New package: the lyric model from Composer, with every source file published as its own subpath.
