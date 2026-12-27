import { TTMLParser } from "@braccato/parsers";
import type { ProviderFn } from "../types.js";
import { createBLyricsRequest } from "./request.js";

export interface BLyricsProviderOptions {
	apiUrl?: string;
	timeout?: number;
}

export function createBLyricsProvider(options: BLyricsProviderOptions = {}): ProviderFn {
	return createBLyricsRequest("https://lyrics-api.boidu.dev/getLyrics", options, (data) => {
		const text = data.ttml;
		if (!text) return null;
		const lyrics = TTMLParser.parse(text);
		if (!lyrics?.length) return null;

		return {
			lyrics,
			songwriters: TTMLParser.metadata(text).songwriters,
			language: data.lang ?? undefined,
			source: "boidu.dev",
			sourceHref: "https://boidu.dev/",
			cacheAllowed: true,
			musicVideoSynced: false,
		};
	});
}
