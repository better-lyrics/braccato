import { describe, expect, it } from "vitest";
import { planTransliterationAlignment } from "./language-align";
import type { WordTiming } from "./word-timing";

const joined: WordTiming[] = Array.from({ length: 4 }, (_, i) => ({
	id: String(i),
	text: "x",
	begin: i,
	end: i + 1,
	sep: "",
	joinsNext: i < 3,
}));

describe("inferred syllable boundaries", () => {
	it("keeps an entire separator run with its preceding syllable", () => {
		const { status, pieces } = planTransliterationAlignment(joined, undefined, "ab— cdefg");
		expect(status).toBe("needs-review");
		expect(pieces?.["0"]).toEqual({ text: "ab", joinerAfter: "— " });
		expect(joined.map(({ id }) => pieces?.[id].text)).toEqual(["ab", "c", "de", "fg"]);
	});

	it("reserves a complete grapheme for every remaining syllable", () => {
		const clusters = ["a\u0301", "👨‍👦", "z", "ø"];
		const { pieces } = planTransliterationAlignment(joined, undefined, clusters.join(""));
		expect(joined.map(({ id }) => pieces?.[id].text)).toEqual(clusters);
		expect(planTransliterationAlignment(joined, undefined, "a👨‍👦b").status).toBe("unresolved");
	});

	it("keeps exact separators at their lexical and syllable boundaries", () => {
		const words = joined.map((word, index) => (index === 1 ? { ...word, sep: " ", joinsNext: false } : word));
		const { status, pieces } = planTransliterationAlignment(words, undefined, "ab-c  d-ef");
		expect(status).toBe("inferred");
		expect(joined.map(({ id }) => pieces?.[id].text)).toEqual(["ab", "c", "d", "ef"]);
	});
});
