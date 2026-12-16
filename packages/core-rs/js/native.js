import init, { decodeWebFont, Renderer } from "../pkg/native/braccato_core_rs.js";
import { installNative } from "./fonts.js";

// One catalog is shared by all views. Never construct a URL from lyrics, CSS,
// language tags or a font name. Only the host can supply trusted font files.
async function readFont(url) {
	const response = await fetch(url, { credentials: "omit", referrerPolicy: "no-referrer" });
	if (!response.ok) throw new Error(`Font request failed (${response.status})`);
	const bytes = new Uint8Array(await response.arrayBuffer());
	if (bytes.length < 12 || bytes.length > 16 * 1024 * 1024) throw new Error("Invalid font size");
	return bytes;
}

function createFace({ url, match }, ready) {
	let bytes;
	let pending;
	return {
		match,
		get bytes() {
			return bytes;
		},
		load() {
			pending ??= Promise.all([readFont(url), ready])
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

function automatic(renderer, faces, options) {
	let selected = [];
	let installed = [];
	let generation = 0;
	let source = "";
	let blocked = false;
	let excluded = false;
	let pending = false;
	const same = (a, b) => a.length === b.length && a.every((face, i) => face === b[i]);

	function apply(next) {
		if (same(installed, next)) return;
		try {
			renderer.setFonts(next.map((face) => face.bytes));
			installed = next;
		} catch (error) {
			// A damaged file must never prevent the host from setting lyrics.
			if (installed.length) renderer.setFonts([]);
			installed = [];
			options.onError?.(error);
		}
	}

	function update(text, reset) {
		if (reset) {
			selected = [];
			excluded = false;
		}
		excluded ||= needsDictionary.test(text) || (options.exclude?.test(text) ?? false);
		if (blocked || !text || excluded) {
			++generation;
			pending = false;
			selected = [];
			apply([]);
			return;
		}
		const next = faces.filter((face) => !face.match || selected.includes(face) || face.match.test(text));
		if (!reset && pending && same(selected, next)) return;
		const ticket = ++generation;
		pending = false;
		selected = next;
		if (next.every((face) => face.bytes)) {
			apply(next);
			return;
		}
		// While a subset is missing, draw via the browser. Switch all faces
		// together, without ever interrupting the clock or replacing the view.
		apply([]);
		pending = true;
		Promise.all(next.map((face) => face.load()))
			.then(() => {
				if (generation !== ticket) return;
				pending = false;
				apply(next);
			})
			.catch((error) => {
				if (generation !== ticket) return;
				pending = false;
				options.onError?.(error);
			});
	}

	return {
		song(lyrics, noLyrics, decorations) {
			source = noLyrics ? "" : songText(lyrics, decorations);
			update(source, true);
		},
		theme(css) {
			// A custom typeface takes precedence over the host's default stack.
			const custom = /(?:^|[;{])\s*(?:--blyrics-[\w-]*font-family|font-family|font)\s*:/im.test(css);
			if (blocked === custom) return;
			blocked = custom;
			update(source, true);
		},
		decoration(text) {
			if (text && !blocked) update(text, false);
		},
		stop() {
			++generation;
			pending = false;
			source = "";
			selected = [];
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
	await Promise.all([ready, ...faces.filter((face) => !face.match).map((face) => face.load())]);
	installNative((mount) => {
		const renderer = new Renderer(mount);
		return { renderer, automatic: automatic(renderer, faces, options) };
	});
}
