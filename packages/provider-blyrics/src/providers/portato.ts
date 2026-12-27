import { QRCParser, parseQRC } from "@braccato/parsers";
import type { ProviderFn } from "../types.js";
import { createBLyricsRequest } from "./request.js";

export interface PortatoProviderOptions {
	apiUrl?: string;
	timeout?: number;
}

export function createPortatoProvider(options: PortatoProviderOptions = {}): ProviderFn {
	return createBLyricsRequest("https://lyrics-api.boidu.dev/qq/getLyrics", options, (data, ctx) => {
		const text = data.lyrics;
		if (!text || data.error) return null;
		const lyrics = parseQRC(text, ctx.duration * 1000, {
			title: ctx.song,
			artist: ctx.artist,
		});
		if (!lyrics.length) return null;

		return {
			lyrics,
			songwriters: QRCParser.metadata(text).songwriters,
			source: "Better Lyrics Portato",
			sourceHref: "https://boidu.dev/",
			musicVideoSynced: false,
			cacheAllowed: true,
		};
	});
}
