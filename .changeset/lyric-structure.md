---
"@braccato/core": minor
---

Use line, word, syllable and letter counts and indices in lyric formulas. `letter.index` now counts across the word. Use `letter.syllable-index` for the old scope, `syllable.letters` instead of `letter.count`, and `letter.duration` for an even share of the syllable. Replace `cluster.index`, `cluster.count` and `cluster.progress` with `letter.index`, `word.letters` and `letter.progress`.
