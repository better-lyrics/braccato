import { beforeEach, describe, expect, it, vi } from "vitest";
import { ProviderChain } from "../chain.js";
import type { LyricSourceResult, ProviderContext, ProviderRegistration } from "../types.js";

function makeCtx(overrides: Partial<ProviderContext> = {}): ProviderContext {
	return {
		song: "Test Song",
		artist: "Test Artist",
		duration: 200,
		signal: new AbortController().signal,
		...overrides,
	};
}

function makeResult(words = "Hello"): LyricSourceResult {
	return {
		lyrics: [{ startTimeMs: 0, words, durationMs: 1000 }],
		source: "test",
		sourceHref: "https://test.com",
	};
}

function makeProvider(
	key: string,
	result: LyricSourceResult | null,
	syncType: "syllable" | "word" | "line" | "unsynced" = "line",
): ProviderRegistration {
	return {
		key,
		displayName: key,
		syncType,
		fetch: vi.fn().mockResolvedValue(result),
	};
}

describe("ProviderChain", () => {
	let chain: ProviderChain;

	beforeEach(() => {
		chain = new ProviderChain();
	});

	describe("register / unregister", () => {
		it("registers providers", () => {
			chain.register(makeProvider("a", makeResult()));
			expect(chain.getRegistered()).toHaveLength(1);
		});

		it("unregisters providers", () => {
			chain.register(makeProvider("a", makeResult()));
			chain.unregister("a");
			expect(chain.getRegistered()).toHaveLength(0);
		});
	});

	describe("fetchLyrics", () => {
		it("keeps fallback providers on the original song if the caller reuses its context", async () => {
			const ctx = makeCtx();
			const fallback = makeProvider("b", null);
			vi.mocked(fallback.fetch).mockImplementation(async ({ song }) => makeResult(song));
			chain.register(makeProvider("a", null));
			chain.register(fallback);
			const pending = chain.fetchLyrics(ctx);
			ctx.song = "Other";
			expect(await pending).toEqual(makeResult("Test Song"));
			expect(await chain.fetchLyrics(makeCtx())).toEqual(makeResult("Test Song"));
			expect(fallback.fetch).toHaveBeenCalledTimes(1);
		});

		it("returns first successful result", async () => {
			chain.register(makeProvider("a", makeResult("From A")));
			chain.register(makeProvider("b", makeResult("From B")));

			const result = await chain.fetchLyrics(makeCtx());

			expect(result).not.toBeNull();
			expect(result!.lyrics![0].words).toBe("From A");
		});

		it("skips null results and tries next", async () => {
			chain.register(makeProvider("a", null, "syllable"));
			chain.register(makeProvider("b", makeResult("From B"), "word"));

			const result = await chain.fetchLyrics(makeCtx());

			expect(result!.lyrics![0].words).toBe("From B");
		});

		it("skips empty lyrics arrays", async () => {
			chain.register(makeProvider("a", { lyrics: [], source: "x", sourceHref: "x" }, "syllable"));
			chain.register(makeProvider("b", makeResult("From B"), "word"));

			const result = await chain.fetchLyrics(makeCtx());

			expect(result!.lyrics![0].words).toBe("From B");
		});

		it("returns null if all providers fail", async () => {
			chain.register(makeProvider("a", null));
			chain.register(makeProvider("b", null));

			const result = await chain.fetchLyrics(makeCtx());

			expect(result).toBeNull();
		});

		it("respects custom priority order", async () => {
			chain.register(makeProvider("a", makeResult("From A"), "syllable"));
			chain.register(makeProvider("b", makeResult("From B"), "line"));

			const result = await chain.fetchLyrics(makeCtx(), {
				priority: ["b", "a"],
			});

			expect(result!.lyrics![0].words).toBe("From B");
		});

		it("skips disabled providers", async () => {
			chain.register(makeProvider("a", makeResult("From A"), "syllable"));
			chain.register(makeProvider("b", makeResult("From B"), "word"));

			const result = await chain.fetchLyrics(makeCtx(), {
				disabled: new Set(["a"]),
			});

			expect(result!.lyrics![0].words).toBe("From B");
		});

		it("applies validation function", async () => {
			chain.register(makeProvider("a", makeResult("Wrong lyrics"), "syllable"));
			chain.register(makeProvider("b", makeResult("Correct lyrics"), "word"));

			const result = await chain.fetchLyrics(makeCtx(), {
				validate: (r) => r.lyrics![0].words.includes("Correct"),
			});

			expect(result!.lyrics![0].words).toBe("Correct lyrics");
		});

		it("calls onProviderResult callback", async () => {
			const onResult = vi.fn();
			chain.register(makeProvider("a", makeResult()));

			await chain.fetchLyrics(makeCtx(), { onProviderResult: onResult });

			expect(onResult).toHaveBeenCalledWith("a", expect.objectContaining({ source: "test" }));
		});

		it("calls onProviderError callback on error", async () => {
			const onError = vi.fn();
			const errorProvider: ProviderRegistration = {
				key: "bad",
				displayName: "bad",
				syncType: "line",
				fetch: vi.fn().mockRejectedValue(new Error("API down")),
			};
			chain.register(errorProvider);

			const result = await chain.fetchLyrics(makeCtx(), { onProviderError: onError });

			expect(result).toBeNull();
			expect(onError).toHaveBeenCalledWith("bad", expect.any(Error));
		});

		it("caches provider results to avoid duplicate fetches", async () => {
			const provider = makeProvider("a", makeResult());
			chain.register(provider);

			await chain.fetchLyrics(makeCtx());
			await chain.fetchLyrics(makeCtx());

			expect(provider.fetch).toHaveBeenCalledTimes(1);
		});

		it("keeps results and misses scoped to the exact song request", async () => {
			const ctx = makeCtx();
			const provider = makeProvider("a", null);
			vi.mocked(provider.fetch).mockResolvedValueOnce(null).mockResolvedValue(makeResult());
			chain.register(provider);
			expect(await chain.fetchLyrics(ctx)).toBeNull();
			for (const patch of [
				{ song: "Other" },
				{ artist: "Guest" },
				{ duration: 201 },
				{ videoId: "id" },
				{ album: "Live" },
			]) {
				Object.assign(ctx, patch);
				expect(await chain.fetchLyrics(ctx)).not.toBeNull();
			}
			expect(provider.fetch).toHaveBeenCalledTimes(6);
		});

		it("shares work for the same signal but validates each result independently", async () => {
			const provider = makeProvider("a", makeResult());
			chain.register(provider);
			const ctx = makeCtx();
			const accepted = chain.fetchLyrics(ctx);
			const rejected = chain.fetchLyrics(ctx, { validate: () => false });
			expect(await accepted).not.toBeNull();
			expect(await rejected).toBeNull();
			expect(provider.fetch).toHaveBeenCalledTimes(1);
		});

		it("does not keep a cancelled result or evict another caller's lookup", async () => {
			const controller = new AbortController();
			const provider = makeProvider("a", makeResult("Current"));
			vi.mocked(provider.fetch).mockResolvedValueOnce(makeResult("Abandoned"));
			chain.register(provider);
			const cancelled = chain.fetchLyrics(makeCtx({ signal: controller.signal }));
			const current = chain.fetchLyrics(makeCtx());
			controller.abort();
			expect(await cancelled).toBeNull();
			expect(await current).toEqual(makeResult("Current"));
			expect(await chain.fetchLyrics(makeCtx())).toEqual(makeResult("Current"));
			expect(provider.fetch).toHaveBeenCalledTimes(2);
		});

		it("keeps a clear or replacement effective during a pending fetch", async () => {
			const provider = makeProvider("a", makeResult());
			chain.register(provider);
			const old = chain.fetchLyrics(makeCtx());
			chain.clearCache();
			await old;
			await chain.fetchLyrics(makeCtx());
			expect(provider.fetch).toHaveBeenCalledTimes(2);
			chain.register(makeProvider("a", makeResult("Replaced")));
			expect(await chain.fetchLyrics(makeCtx())).toEqual(makeResult("Replaced"));
		});

		it("does not restore stale slots when a previous song finishes later", async () => {
			const provider = makeProvider("a", makeResult("Current"));
			let release!: (result: LyricSourceResult) => void;
			vi.mocked(provider.fetch).mockReturnValueOnce(
				new Promise((resolve) => {
					release = resolve;
				}),
			);
			chain.register(provider);
			const old = chain.fetchLyrics(makeCtx({ song: "Old" }));
			await chain.fetchLyrics(makeCtx());
			release(makeResult("Old"));
			await old;
			expect(await chain.fetchLyrics(makeCtx())).toEqual(makeResult("Current"));
			expect(provider.fetch).toHaveBeenCalledTimes(2);
		});

		it("retries a failed provider on the next lookup", async () => {
			const provider = makeProvider("a", makeResult());
			vi.mocked(provider.fetch).mockRejectedValueOnce(new Error("Offline"));
			chain.register(provider);
			expect(await chain.fetchLyrics(makeCtx())).toBeNull();
			expect(await chain.fetchLyrics(makeCtx())).toEqual(makeResult());
		});

		it("allows an immediate retry with the same signal from the error callback", async () => {
			const provider = makeProvider("a", makeResult());
			vi.mocked(provider.fetch).mockRejectedValueOnce(new Error("Offline"));
			chain.register(provider);
			const ctx = makeCtx();
			let retry: Promise<LyricSourceResult | null> | undefined;
			const result = await chain.fetchLyrics(ctx, {
				onProviderError() {
					retry = chain.fetchLyrics(ctx);
				},
			});
			expect(result).toBeNull();
			expect(await retry).toEqual(makeResult());
			expect(provider.fetch).toHaveBeenCalledTimes(2);
		});

		it("allows a provider to start a second lookup before returning its promise", async () => {
			const provider = makeProvider("a", makeResult());
			vi.mocked(provider.fetch).mockImplementationOnce((ctx) => chain.fetchLyrics(ctx));
			chain.register(provider);
			expect(await chain.fetchLyrics(makeCtx())).toEqual(makeResult());
			expect(provider.fetch).toHaveBeenCalledTimes(2);
		});

		it("clearCache allows refetching", async () => {
			const provider = makeProvider("a", makeResult());
			chain.register(provider);

			await chain.fetchLyrics(makeCtx());
			chain.clearCache();
			await chain.fetchLyrics(makeCtx());

			expect(provider.fetch).toHaveBeenCalledTimes(2);
		});

		it("returns null on aborted signal", async () => {
			const controller = new AbortController();
			controller.abort();

			chain.register(makeProvider("a", makeResult()));

			const result = await chain.fetchLyrics(makeCtx({ signal: controller.signal }));

			expect(result).toBeNull();
		});
	});

	describe("default priority", () => {
		it("sorts by sync type: syllable > word > line > unsynced", async () => {
			const calls: string[] = [];

			const mkTracked = (key: string, syncType: "syllable" | "word" | "line" | "unsynced"): ProviderRegistration => ({
				key,
				displayName: key,
				syncType,
				fetch: vi.fn().mockImplementation(async () => {
					calls.push(key);
					return null;
				}),
			});

			chain.register(mkTracked("unsynced", "unsynced"));
			chain.register(mkTracked("syllable", "syllable"));
			chain.register(mkTracked("line", "line"));
			chain.register(mkTracked("word", "word"));

			await chain.fetchLyrics(makeCtx());

			expect(calls).toEqual(["syllable", "word", "line", "unsynced"]);
		});
	});
});
