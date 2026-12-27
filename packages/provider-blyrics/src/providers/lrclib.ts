import { LRCParser, type LyricParser, PlainParser } from "@braccato/parsers";
import type { ProviderFn } from "../types.js";

const DEFAULT_API_URL = "https://lrclib.net/api/get";
const DEFAULT_CLIENT_HEADER = "Braccato (https://github.com/braccato)";

export interface LRCLibProviderOptions {
	apiUrl?: string;
	clientHeader?: string;
	timeout?: number;
}

function createProvider(
	options: LRCLibProviderOptions,
	field: "syncedLyrics" | "plainLyrics",
	parser: LyricParser,
): ProviderFn {
	const { apiUrl = DEFAULT_API_URL, clientHeader = DEFAULT_CLIENT_HEADER, timeout = 10000 } = options;
	const synced = field === "syncedLyrics";

	return async (ctx) => {
		const url = new URL(apiUrl);
		url.searchParams.append("track_name", ctx.song);
		url.searchParams.append("artist_name", ctx.artist);
		if (ctx.album) url.searchParams.append("album_name", ctx.album);
		url.searchParams.append("duration", String(ctx.duration));

		const response = await fetch(url.toString(), {
			headers: { "Lrclib-Client": clientHeader },
			signal: AbortSignal.any([ctx.signal, AbortSignal.timeout(timeout)]),
		});
		if (!response.ok) return null;

		const text = (await response.json())[field];
		if (!text) return null;
		const lyrics = synced ? parser.parse(text, ctx.duration * 1000) : parser.parse(text);
		if (lyrics.length === 0) return null;

		return {
			lyrics,
			...(synced && { songwriters: parser.metadata(text).songwriters }),
			source: "LRCLib",
			sourceHref: "https://lrclib.net/",
			cacheAllowed: synced,
		};
	};
}

export function createLRCLibSyncedProvider(options: LRCLibProviderOptions = {}): ProviderFn {
	return createProvider(options, "syncedLyrics", LRCParser);
}

export function createLRCLibPlainProvider(options: LRCLibProviderOptions = {}): ProviderFn {
	return createProvider(options, "plainLyrics", PlainParser);
}
