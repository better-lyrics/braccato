import { readFileSync } from "node:fs";
import { initSync } from "./dist/lyrics_theme.js";

initSync({ module: readFileSync(new URL("./dist/lyrics_theme_bg.wasm", import.meta.url)) });
export { compile_lyrics, complete_lyrics, describe_lyrics } from "./dist/lyrics_theme.js";
