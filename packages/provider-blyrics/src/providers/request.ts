import type { LyricSourceResult, ProviderContext, ProviderFn } from "../types.js";

interface ResponseData {
	ttml?: string;
	lang?: string | null;
	lyrics?: string;
	error?: unknown;
}

export function createBLyricsRequest(
	defaultApiUrl: string,
	{ apiUrl = defaultApiUrl, timeout = 10000 }: { apiUrl?: string; timeout?: number },
	read: (data: ResponseData, context: ProviderContext) => LyricSourceResult | null,
): ProviderFn {
	return async (ctx) => {
		const url = new URL(apiUrl);
		const params = url.searchParams;
		params.append("s", ctx.song);
		params.append("a", ctx.artist);
		params.append("d", String(ctx.duration));
		if (ctx.album) params.append("al", ctx.album);

		const response = await fetch(url.href, {
			signal: AbortSignal.any([ctx.signal, AbortSignal.timeout(timeout)]),
		});
		return response.ok ? read(await response.json(), ctx) : null;
	};
}
