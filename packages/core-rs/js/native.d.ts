import type { WasmSource } from "./renderer.js";

/** Prepare the optional native module and default fonts for subsequent views.
 * Only supply trusted, fixed asset URLs. Omit match to prewarm a face. */
export function enableNativeText(options: {
	wasm?: WasmSource;
	fonts: readonly { url: string | URL; match?: RegExp }[];
	/** Use browser text for songs known to need other fonts. */
	exclude?: RegExp;
	onError?(error: unknown): void;
}): Promise<void>;
