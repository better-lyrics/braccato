---
"@braccato/insync": patch
---

Speed up loading, validating and exporting TTML projects with many lines, translations or nested annotations. Reduce delays when editing, syncing, folding and skipping repeated sections that share timing. Nudging or stretching a selection of syllables and finding shared timing across groups now take less time on large projects. Transliteration alignment scans possible syllable boundaries once, preserving separators and whole graphemes.

Marking words explicit across a song, selecting, merging and deleting syllables, reconciling splits across repeated lines and copying or moving words with readings now avoid repeated scans and copies.

Display aligned transliterations without rebuilding every source word. Reuse word boundaries when splitting syllables and skip redundant checks when finding gaps and zero-length words. Linked timing edits reuse unchanged readings, and checks for stale translations skip lines without generated text. Editing a timed line now reuses matching syllables and allocates IDs only when needed.

Extract background vocals and import raw line text with fewer passes over the words. An empty timing list now leaves new words untimed instead of throwing during a text edit.
