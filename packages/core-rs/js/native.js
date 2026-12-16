import init, { decodeWebFont, Renderer } from "../pkg/native/braccato_core_rs.js";
import { installNative } from "./fonts.js";

import { downloadThemeFont, themeFonts } from "./themeFonts.js";

// The host supplies fixed URLs for packaged faces. Theme faces have their
// own transport, with an explicit origin policy and bounded downloads.
async function readFont(url) {
	const response = await fetch(url, { credentials: "omit", referrerPolicy: "no-referrer" });
	if (!response.ok) throw new Error(`Font request failed (${response.status})`);
	const bytes = new Uint8Array(await response.arrayBuffer());
	if (bytes.length < 12 || bytes.length > 16 * 1024 * 1024) throw new Error("Invalid font size");
	return bytes;
}

function createFace({ url, match, family }, ready, read = readFont) {
	let bytes;
	let pending;
	return {
		match,
		family: family?.trim().toLowerCase(),
		get bytes() {
			return bytes;
		},
		load() {
			pending ??= Promise.all([read(url), ready])
				.then(([file]) => {
					bytes = new DataView(file.buffer).getUint32(0) === 0x774f4632 ? decodeWebFont(file) : file;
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

// The packaged module keeps the Thai dictionary. Defer other dictionary
// scripts to browser layout even if a host supplies a font covering them.
const needsDictionary =
	/[\p{Script=Khmer}\p{Script=Lao}\p{Script=Myanmar}\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}]/u;

function automatic(renderer, faces, options, inspect) {
	let installed = [];
	let generation = 0;
	let source = "";
	const additions = new Set();
	let theme = {};
	const same = (a, b) => a.length === b.length && a.every((face, i) => face === b[i]);

	function apply(next) {
		if (same(installed, next)) return;
		try {
			renderer.setFonts(
				next.map((face) => face.bytes),
				Boolean(theme.remote || theme.family),
			);
			installed = next;
		} catch (error) {
			// A damaged file must never prevent the host from setting lyrics.
			if (installed.length) renderer.setFonts([]);
			installed = [];
			options.onError?.(error);
		}
	}

	// The generation belongs to both requests of a web font (stylesheet and
	// binary). Never apply an old theme or touch a destroyed renderer.
	async function update() {
		const ticket = ++generation;
		if (theme.blocked || !source || needsDictionary.test(source) || options.exclude?.test(source)) {
			apply([]);
			return;
		}
		try {
			const matches = (face) => !face.match || face.match.test(source);
			const next = faces.filter((face) => !face.family && matches(face));
			if (theme.family) next.unshift(...faces.filter((face) => face.family === theme.family && matches(face)));
			if (theme.remote) {
				const selection = theme.remote(source);
				if (!Array.isArray(selection)) apply([]);
				const remote = Array.isArray(selection) ? selection : await selection;
				if (ticket !== generation) return;
				if (!remote.length || remote.length + next.length > 32) {
					apply([]);
					return;
				}
				next.unshift(...remote);
			}
			if (!next.every((face) => face.bytes)) {
				// Use browser text until all matching subsets can switch together.
				apply([]);
				await Promise.all(next.map((face) => face.load()));
			}
			if (ticket === generation) apply(next);
		} catch (error) {
			if (ticket !== generation) return;
			apply([]);
			options.onError?.(error);
		}
	}

	return {
		song(lyrics, noLyrics, decorations) {
			additions.clear();
			source = noLyrics ? "" : songText(lyrics, decorations);
			void update();
		},
		theme(css) {
			try {
				theme = inspect(renderer.container, css, faces);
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
				void update();
			}
		},
		stop() {
			++generation;
			additions.clear();
			source = "";
		},
	};
}

/** Prepare native text for new views, leaving existing clocks and canvases intact. */
export async function enableNativeText(options) {
	if (!options.fonts.length || options.fonts.length > 32) throw new Error("Expected 1–32 font sources");
	for (const re of [options.exclude, ...options.fonts.map((face) => face.match)]) {
		if (re?.global || re?.sticky) throw new Error("Font matchers must be stateless");
	}
	const ready = init(options.wasm === undefined ? undefined : { module_or_path: options.wasm });
	const faces = options.fonts.map((face) => createFace(face, ready));
	await Promise.all([ready, ...faces.filter((face) => !face.match && !face.family).map((face) => face.load())]);
	const inspect = themeFonts(options.themeFonts, (url) => createFace({ url }, ready, downloadThemeFont));
	installNative((mount) => {
		const renderer = new Renderer(mount);
		return { renderer, automatic: automatic(renderer, faces, options, inspect) };
	});
}
