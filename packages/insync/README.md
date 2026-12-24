# @braccato/insync

The lyric model that [Composer](https://composer.betterlyrics.org) runs on. It holds lines, background vocals and word and syllable timing, the edits Composer makes to them, and the code that reads and writes TTML.

## Install

```bash
npm i @braccato/insync
```

## Usage

The package has no main entry point. Import each module by its path:

```typescript
import { parseTtml } from "@braccato/insync/ttml/read";
import { generateProjectTtml } from "@braccato/insync/ttml/write";
import { lineText } from "@braccato/insync/line-text";

const { lines, metadata, agents, groups } = parseTtml(ttmlString, "|");
const firstLine = lineText(lines[0], "|");
```

`parseTtml` and `lineText` take the split character as their second argument. It marks where a word breaks into syllables (`"|"` above).

## Versioning

Until 1.0, a minor release may rename a module or change a function signature. A patch release never does. Pin a minor range such as `~0.1.0`.
