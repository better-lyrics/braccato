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

function songText(lyrics, decorations) {
	const parts = [];
	for (const line of lyrics) {
		parts.push(line.words);
		for (const part of line.parts ?? []) parts.push(part.words);
		if (decorations?.translations) parts.push(line.translation?.text, ...Object.values(line.translations ?? {}));
		if (decorations?.romanizations) {
			parts.push(line.romanization);
			for (const part of line.timedRomanization ?? []) parts.push(part.words);
		}
	}
	return parts.join(" ");
}

const FONT_WAIT_MS = 1000;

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
	let source = "";
	let language;
	const additions = new Set();
	let theme = {};
	let usable = [];
	let hold;
	const same = (a, b) => a.length === b.length && a.every((face, i) => face === b[i]);

	function apply(next) {
		// Reading renderer.canvas opts into a single output surface. The
		// transcript is a stable sibling of every presentation canvas.
		clearTimeout(hold);
		if (options.readSubset) renderer.container.removeAttribute("data-fonts-pending");
		if (next.length && same(installed, next)) return;
		try {
			renderer.setFonts(
				next.map((face) => face.bytes),
				true,
				!next.length,
			);
			installed = next;
		} catch (error) {
			// A damaged file must never prevent the host from setting lyrics.
			renderer.setFonts([], false, true);
			installed = [];
			options.onError?.(error);
		}
	}

	// The generation belongs to both requests of a web font (stylesheet and
	// binary). Never apply an old theme or touch a destroyed renderer.
	async function update(retry = true) {
		window.removeEventListener("online", update);
		const ticket = ++generation;
		if (!source || !subset) return;
		try {
			const matches = (face) => !face.match || face.match.test(source);
			const next = faces.filter((face) => !face.family && matches(face));
			if (theme.family) next.unshift(...faces.filter((face) => face.family === theme.family && matches(face)));
			if (!options.readSubset && !installed.length && next.length && next.every((face) => face.bytes)) apply(next);
			const ready = async (faces) => {
				const results = await Promise.allSettled(faces.map((face) => face.load()));
				if (ticket === generation)
					for (const result of results) if (result.status === "rejected") options.onError?.(result.reason);
				return faces.filter((face) => face.bytes);
			};
			const failed = (error) => {
				if (ticket === generation) options.onError?.(error);
				return [];
			};
			const packaged = ready(next);
			const subsets = Promise.resolve(options.subsets?.(source, language))
				.then(async (files) => {
					const wanted = (files ?? []).slice(0, 256).map(subset);
					if (options.readSubset) {
						await Promise.all(wanted.map((face) => face.load()));
						return wanted;
					}
					const loaded = await ready(wanted);
					if (ticket === generation && loaded.length < wanted.length) {
						window.addEventListener("online", update, { once: true });
					}
					return loaded;
				})
				.catch((error) => {
					if (!options.readSubset) return failed(error);
					if (ticket === generation) {
						window.addEventListener("online", update, { once: true });
						apply([]);
						options.onError?.(error);
					}
					return null;
				});
			const external = Promise.resolve(theme.remote?.(source))
				.then((faces) => ready(faces ?? []))
				.catch(failed);
			const local = await packaged;
			if (ticket !== generation) return;
			if (!options.readSubset && !installed.length && local.length) apply(local);
			const selected = await subsets;
			if (ticket !== generation) return;
			if (!selected) {
				if (retry && navigator.onLine) {
					setTimeout(() => {
						if (ticket === generation) void update(false);
					}, 500);
				}
				return;
			}
			const fallback = [...local, ...selected];
			usable = fallback;
			if (!theme.remote || (!installed.length && fallback.length)) apply(fallback);
			const remote = await external;
			if (ticket !== generation) return;
			if (theme.remote && !remote.length) window.addEventListener("online", update, { once: true });
			apply([...remote, ...fallback]);
		} catch (error) {
			if (ticket !== generation) return;
			apply([]);
			options.onError?.(error);
		}
	}

	return {
		song(lyrics, noLyrics, decorations, lang) {
			++songId;
			requested.clear();
			language = lang;
			additions.clear();
			source = noLyrics ? " " : songText(lyrics, decorations);
			usable = [];
			clearTimeout(hold);
			if (options.readSubset) {
				const holding = !!(installed.length && source);
				renderer.container.toggleAttribute("data-fonts-pending", holding);
				if (holding) hold = setTimeout(() => apply(usable), FONT_WAIT_MS);
			}
			dictionariesFor(source);
			void update();
		},
		theme(css) {
			try {
				theme = inspect(renderer, css, faces);
			} catch (error) {
				theme = { blocked: true };
				options.onError?.(error);
			}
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
				source += added;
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
			clearTimeout(hold);
			renderer.container.removeAttribute("data-fonts-pending");
			++songId;
			++generation;
			additions.clear();
			source = "";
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
