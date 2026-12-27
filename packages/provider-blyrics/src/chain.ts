import type { LyricSourceResult, ProviderContext, ProviderRegistration } from "./types.js";

export interface ChainOptions {
	priority?: string[];
	disabled?: Set<string>;
	validate?: (result: LyricSourceResult) => boolean;
	onProviderResult?: (key: string, result: LyricSourceResult | null) => void;
	onProviderError?: (key: string, error: Error) => void;
}

// One slot per provider. Only callers with the same cancellation signal can share a pending fetch.
interface Lookup {
	signal?: AbortSignal;
	pending?: Promise<LyricSourceResult | null>;
	result: LyricSourceResult | null;
}

const syncOrder = { syllable: 0, word: 1, line: 2, unsynced: 3 };

export class ProviderChain {
	private providers = new Map<string, ProviderRegistration>();
	private current?: Omit<ProviderContext, "signal"> & { cache: Map<string, Lookup> };

	register(registration: ProviderRegistration): void {
		this.providers.set(registration.key, registration);
		this.current?.cache.delete(registration.key);
	}

	unregister(key: string): void {
		this.providers.delete(key);
		this.current?.cache.delete(key);
	}

	getRegistered(): ProviderRegistration[] {
		return Array.from(this.providers.values());
	}

	clearCache(): void {
		this.current = undefined;
	}

	async fetchLyrics(ctx: ProviderContext, options: ChainOptions = {}): Promise<LyricSourceResult | null> {
		const { priority, disabled, validate, onProviderResult, onProviderError } = options;

		const { song, artist, duration, album, videoId, signal } = ctx;
		if (signal.aborted) return null;
		const order = priority ?? this.defaultPriority();
		// Keep fallback requests on the same song even if the caller reuses its context.
		const request = { song, artist, duration, album, videoId, signal };
		const cache = this.cacheFor(request);

		for (const key of order) {
			if (signal.aborted) return null;
			if (disabled?.has(key)) continue;

			let lookup = cache.get(key);
			// A synchronous listener can reenter before fetch returns. Only share a promise once it exists.
			if (lookup?.signal && (!lookup.pending || lookup.signal !== signal)) lookup = undefined;
			let failure: Error | undefined;
			try {
				if (!lookup || cache !== this.current?.cache) {
					const provider = this.providers.get(key);
					if (!provider) continue;
					lookup = { signal, result: null };
					cache.set(key, lookup);
					lookup.pending = provider.fetch({ ...request });
				}

				if (lookup.pending) {
					lookup.result = await lookup.pending;
					if (signal.aborted) return null;
					lookup.pending = undefined;
					lookup.signal = undefined;
				}

				const { result } = lookup;
				onProviderResult?.(key, result);

				if (result?.lyrics && result.lyrics.length > 0) {
					if (validate && !validate(result)) continue;
					return result;
				}
			} catch (err) {
				if (signal.aborted) return null;
				failure = err instanceof Error ? err : new Error(String(err));
			} finally {
				// A cancelled or failed lookup must not evict a newer request.
				if (lookup?.signal && cache.get(key) === lookup) cache.delete(key);
			}
			// A callback may immediately retry with the same signal.
			if (failure) onProviderError?.(key, failure);
		}

		return null;
	}

	private cacheFor({ song, artist, duration, album, videoId }: ProviderContext): Map<string, Lookup> {
		const current = this.current;
		if (
			current &&
			current.song === song &&
			current.artist === artist &&
			current.duration === duration &&
			current.album === album &&
			current.videoId === videoId
		) {
			return current.cache;
		}
		const cache = new Map<string, Lookup>();
		this.current = { song, artist, duration, album, videoId, cache };
		return cache;
	}

	private defaultPriority(): string[] {
		return Array.from(this.providers.values())
			.sort((a, b) => (syncOrder[a.syncType] ?? 99) - (syncOrder[b.syncType] ?? 99))
			.map((p) => p.key);
	}
}
