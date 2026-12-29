import { decodeWebFont } from "../pkg/braccato_core_rs.js";
import { downloadThemeFont, themeFonts } from "./themeFonts.js";

// The host supplies fixed URLs for packaged faces. Theme faces have their
// own transport, with an explicit origin policy and bounded downloads.
async function readAsset(url) {
	const response = await fetch(url, { credentials: "omit", referrerPolicy: "no-referrer" });
	if (!response.ok) throw new Error(`Asset request failed (${response.status})`);
	const bytes = new Uint8Array(await response.arrayBuffer());
	if (bytes.length < 12 || bytes.length > 16 * 1024 * 1024) throw new Error("Invalid asset size");
	return bytes;
}

function createFace({ url, match, family }, read = readAsset) {
	let bytes;
	let pending;
	return {
		match,
		family: family?.trim().toLowerCase(),
		get bytes() {
			return bytes;
		},
		load() {
			pending ??= read(url)
				.then((file) => {
					bytes =
						new DataView(file.buffer, file.byteOffset, file.byteLength).getUint32(0) === 0x774f4632
							? decodeWebFont(file)
							: file;
					return bytes;
				})
				.catch((error) => {
					pending = undefined; // Allow a later song to retry.
					throw error;
				});
			return pending;
		},
	};
}

function songText(lyrics) {
	const parts = [];
	for (const line of lyrics) {
		parts.push(line.words);
		for (const part of line.parts ?? []) parts.push(part.words);
	}
	return parts.join(" ");
}

function decorationText(lyrics, decorations) {
	const parts = [];
	for (const line of lyrics) {
		if (decorations?.translations) parts.push(line.translation?.text, ...Object.values(line.translations ?? {}));
		if (decorations?.romanizations) {
			parts.push(line.romanization);
			for (const part of line.timedRomanization ?? []) parts.push(part.words);
		}
	}
	return parts.join(" ").trim();
}

const EXTRA_FONT_WAIT_MS = 1000;
const SONG_FONT_WAIT_MS = 3000;
const FONT_LIMIT_MS = 10000;
const FONT_RETRY_MS = [500, 1000, 2000];

const dictionaries = new Map();

function loadDictionary(renderer, name, options, current) {
	const url = options.dictionaryUrl?.(name) ?? new URL(`../pkg/dictionaries/${name}.bin`, import.meta.url).href;
	const file = dictionaries.get(url) ?? readAsset(url);
	dictionaries.set(url, file);
	file
		.then((bytes) => {
			if (current()) renderer.addDictionary(name, bytes);
		})
		.catch((error) => {
			if (dictionaries.get(url) === file) dictionaries.delete(url);
			if (current()) options.onError?.(error);
		});
}

function automatic(renderer, faces, options, inspect, subset) {
	let installed = [];
	let generation = 0;
	let songId = 0;
	const requested = new Set();
	function dictionariesFor(text) {
		if (!/[^\p{ASCII}]/u.test(text)) return;
		const id = songId;
		for (const name of renderer.missingDictionaries(text)) {
			if (requested.has(name)) continue;
			requested.add(name);
			loadDictionary(renderer, name, options, () => id === songId);
		}
	}
	let queued = false;
	let song = "";
	let decorations = "";
	let language;
	const additions = new Set();
	let theme = {};
	let retries = 0;
	let limit;
	let settle;
	let songStart = 0;
	let transcript = false;
	const undrawn = () => !installed.length || renderer.container.hasAttribute("data-fonts-pending");
	const same = (a, b) => a.length === b.length && a.every((face, i) => face === b[i]);

	function apply(...choices) {
		// Reading renderer.canvas opts into a single output surface. The
		// transcript is a stable sibling of every presentation canvas.
		const waiting = undrawn();
		clearTimeout(limit);
		if (options.readSubset) renderer.container.removeAttribute("data-fonts-pending");
		for (const next of choices) {
			if (!next.length) continue;
			if (same(installed, next)) return;
			try {
				renderer.setFonts(
					next.map((face) => face.bytes),
					true,
				);
				installed = next;
				transcript = false;
				return;
			} catch (error) {
				// A damaged file must never prevent the host from setting lyrics.
				options.onError?.(error);
			}
		}
		if (!waiting) return;
		renderer.setFonts([], false, true);
		installed = [];
		transcript = true;
	}

	// The generation belongs to both requests of a web font (stylesheet and
	// binary). Never apply an old theme or touch a destroyed renderer.
	async function update() {
		window.removeEventListener("online", update);
		const ticket = ++generation;
		if (!song || !subset) return;
		const text = song + decorations;
		const current = () => ticket === generation;
		const failed = (error) => {
			if (current()) options.onError?.(error);
		};
		const load = (faces) => Promise.all(faces.map((face) => face.load().catch(failed)));
		const loaded = (faces) => faces.filter((face) => face.bytes);
		const choose = async (text) => {
			try {
				const files = text ? await options.subsets?.(text, language) : [];
				return (files ?? []).slice(0, 256).map(subset);
			} catch (error) {
				failed(error);
			}
		};
		const matches = (face) => !face.match || face.match.test(text);
		const packaged = faces.filter((face) => !face.family && matches(face));
		const family = theme.family ? faces.filter((face) => face.family === theme.family && matches(face)) : [];
		const { remote } = theme;
		let themed = family;
		let needed = null;
		let extra = null;
		const draw = () => {
			const base = loaded([...packaged, ...(needed ?? [])]);
			const styled = [...loaded(themed), ...base];
			const translated = loaded(extra ?? []);
			const all = [...new Set([...styled, ...translated])];
			if (all.length) apply(all, styled, [...new Set([...base, ...translated])], base, loaded(packaged));
		};
		settle = (last) => {
			if (undrawn()) draw();
			if (last && undrawn()) apply();
		};
		const retry = () => {
			window.addEventListener("online", update, { once: true });
			if (retries === FONT_RETRY_MS.length) return settle(true);
			setTimeout(() => {
				if (current()) void update();
			}, FONT_RETRY_MS[retries++]);
		};
		const eager = () => !options.readSubset && !installed.length && family.every((face) => face.bytes);
		if (eager() && packaged.length && packaged.every((face) => face.bytes)) draw();
		const familyLoad = load(family);
		const external = (async () => {
			try {
				const remoteFaces = (await remote?.(text)) ?? [];
				themed = [...family, ...remoteFaces];
				await Promise.all([familyLoad, load(remoteFaces)]);
			} catch (error) {
				failed(error);
			}
		})();
		const chosen = Promise.all([choose(song), choose(decorations)]);
		await load(packaged);
		if (!current()) return;
		if (eager() && loaded(packaged).length) draw();
		[needed, extra] = await chosen;
		if (!current()) return;
		const additional = load(extra ?? []);
		await load(needed ?? []);
		if (!current()) return;
		const complete = !!needed && [...packaged, ...needed].every((face) => face.bytes);
		if (!complete) retry();
		const optional = Promise.all([additional, installed.length ? external : familyLoad]);
		const wait = Math.max(0, songStart + EXTRA_FONT_WAIT_MS - performance.now());
		await Promise.race([optional, new Promise((resolve) => setTimeout(resolve, wait))]);
		if (!current()) return;
		const outdated = loaded(needed ?? []).some((face) => !installed.includes(face));
		if ((complete || !options.readSubset) && (undrawn() || outdated)) draw();
		await Promise.all([additional, external]);
		if (!current()) return;
		if (complete || transcript || !undrawn()) draw();
		if (remote && !loaded(themed).length) window.addEventListener("online", update, { once: true });
		if (complete && !extra?.every((face) => face.bytes)) retry();
	}

	return {
		song(lyrics, noLyrics, shown, lang) {
			++songId;
			requested.clear();
			language = lang;
			additions.clear();
			song = noLyrics ? " " : songText(lyrics);
			decorations = noLyrics ? "" : decorationText(lyrics, shown);
			retries = 0;
			clearTimeout(limit);
			if (options.readSubset)
				renderer.container.toggleAttribute("data-fonts-pending", !!((installed.length || transcript) && song));
			songStart = performance.now();
			limit = setTimeout(() => {
				limit = setTimeout(() => settle?.(true), FONT_LIMIT_MS - SONG_FONT_WAIT_MS);
				settle?.();
			}, SONG_FONT_WAIT_MS);
			dictionariesFor(song + decorations);
			void update();
		},
		theme(css) {
			try {
				theme = inspect(renderer, css, faces);
			} catch (error) {
				theme = { blocked: true };
				options.onError?.(error);
			}
			retries = 0;
			void update();
		},
		decoration(text) {
			// Remember late subsets across theme changes without retaining each
			// version of a translation or scanning the entire song on every line.
			if (!text) return;
			let added = "";
			for (const char of text) {
				if (additions.has(char)) continue;
				additions.add(char);
				added += char;
			}
			if (added) {
				decorations += added;
				retries = 0;
				dictionariesFor(added);
				if (!queued) {
					queued = true;
					queueMicrotask(() => {
						queued = false;
						void update();
					});
				}
			}
		},
		stop() {
			window.removeEventListener("online", update);
			clearTimeout(limit);
			renderer.container.removeAttribute("data-fonts-pending");
			++songId;
			++generation;
			additions.clear();
			song = "";
			decorations = "";
		},
	};
}

let catalog;
export function configureFonts(options) {
	if (!options || options === catalog?.options) return;
	const faces = options.fonts.map((face) => {
		if (face.match?.global || face.match?.sticky) throw new Error("Font matchers must be stateless");
		return createFace(face);
	});
	const inspect = themeFonts(options.themeFonts, (url) =>
		createFace({ url }, (address) => options.readThemeFont?.(address) ?? downloadThemeFont(address)),
	);
	const cache = new Map();
	function subset(url) {
		const face = cache.get(url) ?? createFace({ url }, options.readSubset);
		cache.delete(url);
		cache.set(url, face);
		if (cache.size > 256) cache.delete(cache.keys().next().value);
		return face;
	}
	catalog = { options, faces, inspect, subset };
	for (const face of faces) if (!face.match && !face.family) void face.load().catch((e) => options.onError?.(e));
}

export function newView(Renderer, mount, fonts) {
	const renderer = new Renderer(mount);
	return {
		renderer,
		automatic:
			catalog && !fonts
				? automatic(renderer, catalog.faces, catalog.options, catalog.inspect, catalog.subset)
				: automatic(renderer, [], catalog?.options ?? {}, () => ({})),
	};
}
