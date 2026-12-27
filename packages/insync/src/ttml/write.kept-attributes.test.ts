import { describe, expect, it } from "vitest";
import type { LyricLine } from "../line";
import { DEFAULT_SPLIT_CHARACTER } from "../split-character-text";
import { parseTtml } from "./read";
import { generateLineTtml, generateTTML } from "./write";

const SPLIT = DEFAULT_SPLIT_CHARACTER;

// Lines as a project saved before line keys from other namespaces were read kept them: `lrc:key` among the kept
// attributes.
const savedBeforeTheFix: LyricLine[] = parseTtml(
	`<tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata" xmlns:itunes="http://music.apple.com/lyric-ttml-internal"><body><div>
<p begin="1.000" end="2.000" itunes:key="L1" ttm:agent="v1">One</p>
<p begin="2.000" end="3.000" itunes:key="L2" ttm:agent="v1">Two</p>
</div></body></tt>`,
	SPLIT,
).lines.map((line, index) => ({
	...line,
	passthrough: {
		attrs: [
			["lrc:key", `L${index + 1}`],
			["x:cue", "3"],
		],
	},
}));

const paragraphOf = (ttml: string, text: string) => ttml.match(new RegExp(`<p [^>]*>${text}</p>`))?.[0];

describe("kept paragraph attributes", () => {
	it("gives an unbound prefix matching an object property a fallback namespace", () => {
		const { lines } = parseTtml(
			'<tt><body><div><p begin="1" end="2" constructor:cue="3">A</p></div></body></tt>',
			SPLIT,
		);
		expect(generateLineTtml(lines[0], SPLIT)).toContain('xmlns:constructor="urn:composer:unbound:constructor"');
	});

	it("keeps namespace declarations local and restores a sibling's missing prefix in the root", () => {
		const parsed = parseTtml(
			`<tt><body><div><p begin="1" end="3"><span begin="1" end="2"><q:b xmlns:q="urn:one" xmlns:r="urn:two"><r:i>A</r:i> </q:b></span><span begin="2" end="3"><q:b>B</q:b></span></p></div></body></tt>`,
			SPLIT,
		);
		const xml = generateLineTtml(parsed.lines[0], SPLIT);
		const root = xml.slice(0, xml.indexOf(">"));
		expect(root).toContain('xmlns:q="urn:one"');
		expect(root).not.toContain("xmlns:r");
		expect(xml).toContain('<q:b xmlns:q="urn:one" xmlns:r="urn:two"><r:i>A</r:i> </q:b></span><span');
	});

	it("regression: a kept line key from another namespace is not written, the rest are", () => {
		// A reader that strips prefixes takes the last of `itunes:key` and a kept `lrc:key` as the line's key, and the
		// kept one goes stale once lines move: the line read another line's translation.
		const ttml = generateTTML({
			metadata: { title: "Test", artists: [], album: "", duration: 30 },
			agents: [{ id: "v1", type: "person", name: "Lead" }],
			lines: [...savedBeforeTheFix].reverse(),
			splitChar: SPLIT,
		});
		const one = paragraphOf(ttml, "One");
		expect(one).toContain('itunes:key="L2"');
		expect(one).toContain('x:cue="3"');
		expect(one).not.toContain("lrc:key");
	});
});
