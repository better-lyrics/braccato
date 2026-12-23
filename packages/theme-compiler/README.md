# @braccato/theme-compiler

Compile Better Lyrics `@lyrics` blocks and request editor diagnostics, completions and hover help.
Pass the whole stylesheet so source positions and variable references stay intact.
Use [@braccato/rics](https://www.npmjs.com/package/@braccato/rics) separately for host styles.

## Node.js

The Node entry point loads the packaged Wasm synchronously. No fetch or build step is required.

```js
import { compile_lyrics, complete_lyrics, describe_lyrics } from "@braccato/theme-compiler";

const source = "@lyrics { line { opacity: 0.5; } }";
const { blocks, rules, errors, warnings } = compile_lyrics(source);
const hover = describe_lyrics(source, source.indexOf("opacity"));
const options = complete_lyrics("@lyrics { line { op", "op", "");
```

Offsets are UTF-16 code units. For completion, pass the source through the cursor, the current token and the remaining source.

## Browser

```js
import init, { compile_lyrics } from "@braccato/theme-compiler/web";

await init();
const result = compile_lyrics("@lyrics { line { opacity: 0.5; } }");
```

The web entry also exports `initSync` for hosts that supply the bytes themselves.
Bundlers can resolve `@braccato/theme-compiler/lyrics_theme_bg.wasm` as an asset.
Both entry points use the same binary.

## Development

Install Rust with the `wasm32-unknown-unknown` target and wasm-pack. Run `pnpm build` and `pnpm test` in this directory.
The build exports `@braccato/theme-compiler/reference.json` for checking documentation against the schema.
It includes Markdown tables, required skill terms and English editor messages keyed by localization ID.

The compiler comes from [Better Lyrics](https://github.com/better-lyrics/better-lyrics/tree/c0bf28d877b720703ca9ea769bca168d7cc1a9dd/theme-compiler)
and retains its [GPL-3.0 license](LICENSE).
