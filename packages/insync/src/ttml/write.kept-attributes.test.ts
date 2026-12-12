import { describe, expect, it } from "vitest";
import { DEFAULT_SPLIT_CHARACTER } from "../split-character-text";
import { parseTtml } from "./read";
import { generateTTML } from "./write";

const SPLIT = DEFAULT_SPLIT_CHARACTER;

const imported = parseTtml(
	`<tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata" xmlns:itunes="http://music.apple.com/lyric-ttml-internal" xmlns:lrc="urn:example:lrc" xmlns:x="urn:example:x"><body><div>
<p begin="1.000" end="2.000" itunes:key="L1" ttm:agent="v1" lrc:key="L1" lrc:agent="v9" lrc:begin="0.000" lrc:end="0.500" x:cue="3">One</p>
<p begin="2.000" end="3.000" itunes:key="L2" ttm:agent="v1" lrc:key="L2">Two</p>
</div></body></tt>`,
	SPLIT,
).lines;

const paragraphOf = (ttml: string, text: string) => ttml.match(new RegExp(`<p [^>]*>${text}</p>`))?.[0];

describe("kept paragraph attributes", () => {
	it("regression: a kept attribute named like one the writer writes on a line is dropped, the rest are kept", () => {
		// A reader that strips prefixes takes the last of `itunes:key` and a kept `lrc:key` as the line's key, and the
		// kept one goes stale once lines move: the line read another line's translation.
		const ttml = generateTTML({
			metadata: { title: "Test", artists: [], album: "", duration: 30 },
			agents: [{ id: "v1", type: "person", name: "Lead" }],
			lines: [...imported].reverse(),
			splitChar: SPLIT,
		});
		const one = paragraphOf(ttml, "One");
		expect(one).toContain('itunes:key="L2"');
		expect(one).toContain('x:cue="3"');
		expect(one).not.toContain("lrc:");
	});
});
