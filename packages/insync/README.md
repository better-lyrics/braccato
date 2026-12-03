# @braccato/insync

The lyric model behind [Composer](https://composer.betterlyrics.org): lines, tracks, syllables, background vocals, timing edits, and TTML read and write. Composer is its first consumer.

## Install

```bash
npm i @braccato/insync
```

## Usage

There is no root entry. Every source file is its own subpath, so you import the file that owns the concept:

```typescript
import { parseTtml } from "@braccato/insync/ttml/read";
import { generateProjectTtml } from "@braccato/insync/ttml/write";
import { lineText } from "@braccato/insync/line-text";

const { lines, metadata, agents, groups } = parseTtml(ttmlString, "|");
const firstLine = lineText(lines[0], "|");
```

The second argument is the split character that marks syllable breaks inside a word.

## Versioning

The package is on 0.x. A minor release can break an import path or a signature; a patch never does. Pin a minor range (`~0.1.0`) if you depend on it outside Composer.
