import type { FontOptions } from "../js/renderer.js";
import type { Renderer } from "../pkg/braccato_core_rs.js";
import type { Face } from "./fonts.js";

export interface Theme {
	family?: string;
	blocked?: boolean;
	remote?(text: string): Face[] | Promise<Face[]>;
}

type Rule = ReturnType<typeof fontRules>[number];

const FONT_LIMIT = 4 * 1024 * 1024;
const CSS_LIMIT = 256 * 1024;
const MAX_SUBSETS = 4;

function allowed(value: string, origins: string[]) {
	try {
		const url = new URL(value);
		if (url.protocol === "https:" && !url.username && !url.password && origins?.includes(url.origin)) {
			return url.href;
		}
	} catch {
		// Relative URLs, local fonts and unsupported sources stay in CSS.
	}
	return null;
}

async function download(url: string, limit: number) {
	const response = await fetch(url, {
		mode: "cors",
		credentials: "omit",
		referrerPolicy: "no-referrer",
		redirect: "error",
		signal: AbortSignal.timeout(8000),
	});
	if (!response.ok || !response.body || Number(response.headers.get("content-length")) > limit) {
		await response.body?.cancel();
		throw new Error("Theme font request failed or exceeded the size limit");
	}
	// Enforce the bound on the decoded stream, even without Content-Length.
	const reader = response.body.getReader();
	const chunks = [];
	let size = 0;
	for (;;) {
		const { done, value } = await reader.read();
		if (done) break;
		size += value.byteLength;
		if (size > limit) {
			await reader.cancel();
			throw new Error("Theme font resource too large");
		}
		chunks.push(value);
	}
	return new Uint8Array(await new Blob(chunks).arrayBuffer());
}

export async function downloadThemeFont(url: string) {
	const file = await download(url, FONT_LIMIT);
	const header = new DataView(file.buffer);
	const signature = header.getUint32(0);
	if (signature === 0x774f4632) {
		if (header.getUint32(16) > 8 * 1024 * 1024) throw new Error("Oversized theme font");
	} else if (signature !== 0x00010000 && signature !== 0x4f54544f) {
		throw new Error("Expected WOFF2, TTF or OTF");
	}
	return file;
}

function familyName(value: string) {
	return value
		.trim()
		.replace(/^(['"])(.*)\1$/, "$2")
		.toLowerCase();
}

function covers(range: string, codes: number[]) {
	if (!range) return true;
	for (const part of range.split(",")) {
		const match = /^U\+([\da-f?]{1,6})(?:-([\da-f]{1,6}))?$/i.exec(part.trim());
		if (!match) continue;
		const from = Number.parseInt(match[1].replaceAll("?", "0"), 16);
		const to = Number.parseInt(match[2] ?? match[1].replaceAll("?", "f"), 16);
		for (const code of codes) {
			if (code >= from && code <= to) return true;
		}
	}
	return false;
}

// Only consume ordinary upright faces. Let CSS choose between ambiguous
// sources (including local() fallbacks) and unsupported styles.
function fontRules(rules: Iterable<CSSRule>) {
	const result = [];
	for (const rule of rules) {
		if (rule.type !== CSSRule.FONT_FACE_RULE) continue;
		const get = (key: string) => (rule as CSSFontFaceRule).style.getPropertyValue(key);
		if (get("font-style") && get("font-style") !== "normal") continue;
		const src = /^url\(["']?([^"')]+)["']?\)/i.exec(get("src"));
		if (!src) continue;
		const [min, max = min] = (get("font-weight") || "400")
			.replace("normal", "400")
			.replace("bold", "700")
			.split(/\s+/)
			.map(Number);
		result.push({ family: familyName(get("font-family")), url: src[1], range: get("unicode-range"), min, max });
	}
	return result;
}

function cached<T>(map: Map<string, T>, key: string, create: () => T) {
	if (map.has(key)) return map.get(key)!;
	if (map.size >= 8) map.delete(map.keys().next().value!);
	const value = create();
	map.set(key, value);
	return value;
}

// Per host catalog, shared by its views. No lyric text, family name or
// language tag is ever interpolated into a network request.
export function themeFonts(policy: FontOptions["themeFonts"], createFace: (url: string) => Face) {
	const sheets = new Map<string, Promise<Rule[]>>();
	const faces = new Map<string, Face>();
	function stylesheet(url: string) {
		return cached(sheets, url, () =>
			download(url, CSS_LIMIT)
				.then((bytes) => {
					// An unattached stylesheet only parses CSS. Never follow nested imports.
					const sheet = new CSSStyleSheet();
					sheet.replaceSync(new TextDecoder().decode(bytes));
					return fontRules(sheet.cssRules);
				})
				.catch((error) => {
					sheets.delete(url);
					throw error;
				}),
		);
	}

	return (renderer: Renderer, css: string, catalog: Face[]): Theme => {
		const family = familyName(renderer.fontFamily.split(",")[0]);
		if (!family) return {};
		if (catalog.some((face) => face.family === family)) return { family };
		if (!policy) return { blocked: true };
		const weight = Number(renderer.fontWeight) || 700;
		const imports: string[] = [];
		const sheet = new CSSStyleSheet();
		const prefix = /(?:\s|\/\*(?:[^*]|\*(?!\/))*\*\/)*@import\s+(?:url\(\s*)?["']?([^"'\s);]+)["']?\s*\)?\s*;/iy;
		let start = 0;
		for (let match = prefix.exec(css); match; match = prefix.exec(css)) {
			const url = allowed(match[1], policy.stylesheetOrigins);
			if (url) imports.push(url);
			start = prefix.lastIndex;
		}
		sheet.replaceSync(css.slice(start));
		const rules = Array.from(sheet.cssRules);
		function matchingFaces(list: Rule[]) {
			const candidates = list.filter((face) => face.family === family);
			// A static face can still be used if the theme asks for a weight it
			// lacks. Keep all unicode-range subsets of the closest available weight.
			const distance = (face: Rule) => Math.max(face.min - weight, weight - face.max, 0);
			const closest = Math.min(...candidates.map(distance));
			return candidates.filter((face) => distance(face) === closest);
		}
		let definitions = matchingFaces(fontRules(rules));
		if (!definitions.length && (!imports.length || imports.length > 2)) return { blocked: true };

		function select(text: string) {
			const urls = new Set<string>();
			let codes: number[] | undefined;
			for (const face of definitions) {
				if (face.range) {
					codes ??= Array.from(new Set(text), (char) => char.codePointAt(0)!);
					if (!covers(face.range, codes)) continue;
				}
				const url = allowed(face.url, policy!.fontOrigins);
				if (!url) return [];
				urls.add(url);
				if (urls.size > MAX_SUBSETS) return [];
			}
			return Array.from(urls, (url) => cached(faces, url, () => createFace(url)));
		}
		return {
			remote(text) {
				if (definitions.length) return select(text);
				return Promise.all(imports.map(stylesheet)).then((lists) => {
					definitions = matchingFaces(lists.flat());
					return select(text);
				});
			},
		};
	};
}
