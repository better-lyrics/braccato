import type { WasmSource } from "./renderer.js";

/** Prepare the optional native module and default fonts for subsequent views.
 * Only supply trusted, fixed asset URLs. Omit match and family to prewarm a face.
 * A named family is only loaded for themes selecting it as their primary lyric font. */
export function enableNativeText(options: {
	wasm?: WasmSource;
	fonts: readonly { url: string | URL; match?: RegExp; family?: string }[];
	/** Optional HTTPS origins for native @font-face files and top-level
	 * @import stylesheets. By default custom web fonts use browser text. */
	themeFonts?: { fontOrigins: readonly string[]; stylesheetOrigins?: readonly string[] };
	/** Use browser text for songs known to need other fonts. */
	exclude?: RegExp;
	onError?(error: unknown): void;
}): Promise<void>;
