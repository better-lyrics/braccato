// Only the optional native module needs access to font bytes. The browser
// still handles the original stylesheet, including unsupported font stacks.
const FONT_LIMIT = 4 * 1024 * 1024;
const CSS_LIMIT = 256 * 1024;
const MAX_SUBSETS = 4;

function allowed(value, origins) {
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

async function download(url, limit) {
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

export async function downloadThemeFont(url) {
	const file = await download(url, FONT_LIMIT);
	const header = new DataView(file.buffer);
	const signature = header.getUint32(0);
	if (signature === 0x774f4632) {
		if (header.getUint32(16) > 8 * 1024 * 1024) throw new Error("Oversized theme font");
	} else if (signature !== 0x00010000 && signature !== 0x4f54544f) {
		throw new Error("Expected WOFF2, TTF or OTF");
	}
	// Reject malformed fonts before passing data to the native decoder. This
	// detached face never enters document.fonts and causes no second request.
	await new FontFace("Braccato validation", file).load();
	return file;
}

function familyName(value) {
	return value
		.trim()
		.replace(/^(['"])(.*)\1$/, "$2")
		.toLowerCase();
}

function covers(range, codes) {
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
function fontRules(rules) {
	const result = [];
	for (const rule of rules) {
		if (rule.type !== CSSRule.FONT_FACE_RULE) continue;
		const get = (key) => rule.style.getPropertyValue(key);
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

function cached(map, key, create) {
	if (map.has(key)) return map.get(key);
	if (map.size >= 8) map.delete(map.keys().next().value);
	const value = create();
	map.set(key, value);
	return value;
}

// Per host catalog, shared by its views. No lyric text, family name or
// language tag is ever interpolated into a network request.
export function themeFonts(policy, createFace) {
	const sheets = new Map();
	const faces = new Map();
	function stylesheet(url) {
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

	return (container, css, catalog) => {
		if (!/font(?:-family)?\s*:/i.test(css)) return {};
		const sheet = container.ownerDocument.getElementById("blyrics-custom-style")?.sheet;
		if (!sheet) return { blocked: true };
		const rules = Array.from(sheet.cssRules);
		const families = new Set();
		for (const rule of rules) {
			if (rule.type === CSSRule.FONT_FACE_RULE || rule.type === CSSRule.IMPORT_RULE) continue;
			if (rule.type !== CSSRule.STYLE_RULE) {
				if (/font(?:-family)?\s*:/i.test(rule.cssText)) return { blocked: true };
				continue;
			}
			for (const key of rule.style) {
				if (key !== "font-family" && !/^--blyrics-[\w-]*font-family$/.test(key)) continue;
				if (key !== "--blyrics-font-family") return { blocked: true };
				families.add(familyName(rule.style.getPropertyValue(key).split(",")[0]));
			}
		}
		if (!families.size) return {};
		const [family] = families;
		if (families.size !== 1 || !family || family.includes("var(")) return { blocked: true };
		if (catalog.some((face) => face.family === family)) return { family };
		if (!policy) return { blocked: true };

		const style = getComputedStyle(container);
		const weight = Number(style.getPropertyValue("--blyrics-font-weight") || style.fontWeight) || 400;
		function matchingFaces(list) {
			const candidates = list.filter((face) => face.family === family);
			// A static face can still be used if the theme asks for a weight it
			// lacks. Keep all unicode-range subsets of the closest available weight.
			const distance = (face) => Math.max(face.min - weight, weight - face.max, 0);
			const closest = Math.min(...candidates.map(distance));
			return candidates.filter((face) => distance(face) === closest);
		}
		let definitions = matchingFaces(fontRules(rules));
		const imports = rules
			.filter((rule) => rule.type === CSSRule.IMPORT_RULE && !rule.media.mediaText)
			.map((rule) => allowed(rule.href, policy.stylesheetOrigins))
			.filter(Boolean);
		if (!definitions.length && (!imports.length || imports.length > 2)) return { blocked: true };

		function select(text) {
			const urls = new Set();
			let codes;
			for (const face of definitions) {
				if (face.range) {
					codes ??= Array.from(new Set(text), (char) => char.codePointAt(0));
					if (!covers(face.range, codes)) continue;
				}
				const url = allowed(face.url, policy.fontOrigins);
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
