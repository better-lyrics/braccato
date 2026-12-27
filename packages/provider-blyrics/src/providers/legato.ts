import { LRCParser } from "@braccato/parsers";
import type { ProviderFn } from "../types.js";
import { createBLyricsRequest } from "./request.js";

export interface LegatoProviderOptions {
	apiUrl?: string;
	timeout?: number;
}

export function createLegatoProvider(options: LegatoProviderOptions = {}): ProviderFn {
	return createBLyricsRequest("https://lyrics-api.boidu.dev/kugou/getLyrics", options, (data, ctx) => {
		const text = data.lyrics;
		if (!text) return null;
		const lyrics = LRCParser.parse(text, ctx.duration * 1000);
		if (!lyrics.length) return null;

		return {
			lyrics,
			songwriters: LRCParser.metadata(text).songwriters,
			source: "Better Lyrics Legato",
			sourceHref: "https://boidu.dev/",
			cacheAllowed: true,
		};
	});
}
