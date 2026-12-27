import { describe, expect, it } from "vitest";
import { mergeEditedTtmlLines, mergedLineIds } from "../line-edited-ttml-lines";
import { lineText } from "../line-text";
import { DEFAULT_SPLIT_CHARACTER } from "../split-character-text";
import { modelledChildTest, readInlineAlternates, ttmlElements } from "./modelled";
import { parseTtml } from "./read";
import { parseTtmlDocument } from "./read-helpers";

// -- Helpers ------------------------------------------------------------------

function ttml(body: string, translations = ""): string {
	return `<tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata" xmlns:itunes="http://music.apple.com/lyric-ttml-internal" xmlns:lrc="urn:example:lrc"><head><metadata><iTunesMetadata xmlns="http://music.apple.com/lyric-ttml-internal"><translations><translation xml:lang="es" type="subtitle">${translations}</translation></translations></iTunesMetadata></metadata></head><body><div>${body}</div></body></tt>`;
}

// -- Tests --------------------------------------------------------------------

it("pairs a unique key even after a text edit and resolves a repeated key by its original content", () => {
	const split = DEFAULT_SPLIT_CHARACTER;
	const first = '<p begin="1" end="2" itunes:key="L1">Red</p>';
	const second = '<p begin="2" end="3" itunes:key="L2">Blue</p>';
	const stored = parseTtml(ttml(first + second), split).lines;
	const edit = parseTtml(
		ttml(first.replace("Red", "Pink") + second.replace("Blue", "Gray") + second, '<text for="L2">Azul</text>'),
		split,
	);
	const merged = mergeEditedTtmlLines(stored, edit, split);
	const ids = [stored[0].id, edit.lines[1].id, stored[1].id];
	expect(merged.map((line) => line.id)).toEqual(ids);
	expect([...mergedLineIds(stored, edit, split).values()]).toEqual(ids);
	expect(merged.map((line) => line.languages?.translations?.es?.main.text)).toEqual([undefined, undefined, "Azul"]);
});

describe("parseTtml · line keys", () => {
	it("reads each line's itunes:key in document order", () => {
		const parsed = parseTtml(
			ttml(
				'<p begin="0:01.000" end="0:02.000" itunes:key="L2">Two</p><p begin="0:02.000" end="0:03.000">None</p><p begin="0:03.000" end="0:04.000" itunes:key="L1">One</p>',
			),
			DEFAULT_SPLIT_CHARACTER,
		);
		expect(parsed.lines.map((line) => lineText(line, DEFAULT_SPLIT_CHARACTER))).toEqual(["Two", "None", "One"]);
		expect(parsed.lineKeys).toEqual(["L2", undefined, "L1"]);
	});

	describe("edge cases", () => {
		it("skips the key of a paragraph that gives no line", () => {
			const parsed = parseTtml(
				ttml(
					'<p begin="0:01.000" end="0:02.000" itunes:key="L1"> </p><p begin="0:02.000" end="0:03.000" itunes:key="L2">Two</p>',
				),
				DEFAULT_SPLIT_CHARACTER,
			);
			expect(parsed.lineKeys).toEqual(["L2"]);
		});

		it("keeps line keys out of the parsed lines", () => {
			const parsed = parseTtml(
				ttml('<p begin="0:01.000" end="0:02.000" itunes:key="L1">One</p>'),
				DEFAULT_SPLIT_CHARACTER,
			);
			expect(Object.keys(parsed.lines[0] ?? {})).not.toContain("key");
		});
	});

	describe("regressions", () => {
		it("regression: a translation for a repeated key belongs to the first paragraph with that key", () => {
			const parsed = parseTtml(
				ttml(
					'<p begin="0:01.000" end="0:02.000" itunes:key="L1">Bravo</p><p begin="0:02.000" end="0:03.000" itunes:key="L1">Bravo again</p>',
					'<text for="L1">Bravo es</text>',
				),
				DEFAULT_SPLIT_CHARACTER,
			);
			expect(parsed.lines[0]?.languages?.translations?.es?.main.text).toBe("Bravo es");
			expect(parsed.lines[1]?.languages?.translations).toBeUndefined();
			expect(parsed.lineKeys).toEqual(["L1", "L1"]);
		});

		it("regression: a line key from another namespace is read as the line's key and not kept", () => {
			// lrc.red writes `lrc:key` beside `itunes:key`. Kept, it went stale once lines moved, and readers that strip
			// prefixes took it in place of the renumbered `itunes:key`, so lines showed other lines' translations.
			const parsed = parseTtml(
				ttml(
					'<p begin="0:01.000" end="0:02.000" itunes:key="L1" lrc:key="L1" lrc:cue="3">One</p><p begin="0:02.000" end="0:03.000" lrc:key="L2">Two</p>',
					'<text for="L2">Dos</text>',
				),
				DEFAULT_SPLIT_CHARACTER,
			);
			expect(parsed.lineKeys).toEqual(["L1", "L2"]);
			expect(parsed.lines[1]?.languages?.translations?.es?.main.text).toBe("Dos");
			expect(parsed.lines.map((line) => line.passthrough?.attrs?.map(([name]) => name))).toEqual([
				["lrc:cue"],
				undefined,
			]);
		});
	});
});

it("reads the current XML children on separate calls", () => {
	const parsed = parseTtmlDocument(
		'<tt><body><div class="kept"><p>X<span ttm:role="x-translation" xml:lang="fr">Y</span></p></div></body></tt>',
	);
	if (!parsed.ok) throw new Error(parsed.message);
	const { doc } = parsed;
	const [body] = doc.getElementsByTagName("body");
	const [section] = body.children;
	const [paragraph] = section.children;
	const inspect = () => [
		readInlineAlternates(paragraph).size,
		modelledChildTest("body", body)(section),
		ttmlElements(doc).paragraphs.length,
	];
	expect(inspect()).toEqual([1, true, 1]);
	paragraph.children.pop();
	paragraph.childNodes.pop();
	section.children.pop();
	section.childNodes.pop();
	expect(inspect()).toEqual([0, false, 0]);
});
