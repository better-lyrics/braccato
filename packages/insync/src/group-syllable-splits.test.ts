import { describe, expect, it } from "vitest";
import { withEvenSyllableSplits } from "./group-syllable-splits";
import { lineFromFields } from "./line-from-fields";
import { lineText } from "./line-text";

describe("withEvenSyllableSplits", () => {
	it("takes the finest split from a different copy for each word", () => {
		const lines = ["a|bcd efgh", "ab|cd ef|gh", "a|b|cd efgh"].map((text, i) =>
			lineFromFields({ id: String(i), agentId: "v", text }, "|"),
		);
		const result = withEvenSyllableSplits(lines, [0, 1, 2], 1, "|");
		expect(result?.map((line) => lineText(line, "|"))).toEqual(Array(3).fill("a|b|cd ef|gh"));
	});

	it("rejects crossing background splits even if every pair appears together somewhere", () => {
		const lines = ["a|b|cd", "a|bc|d", "ab|c|d"].map((backgroundText, i) =>
			lineFromFields({ id: String(i), agentId: "v", text: "x", backgroundText }, "|"),
		);
		expect(withEvenSyllableSplits(lines, [0, 1, 2], 1, "|")).toBeNull();
	});

	it("splits each timed word at its own offsets and leaves the tail untimed", () => {
		const words = [
			{ id: "a", text: "abcd", sep: " ", begin: 0, end: 4, joinsNext: false },
			{ id: "e", text: "efgh", sep: " ", begin: 5, end: 9, joinsNext: false },
		];
		const timed = lineFromFields({ id: "1", agentId: "v", text: "abcd efgh ij", words }, "|");
		const split = lineFromFields({ id: "2", agentId: "v", text: "a|b|cd ef|gh i|j" }, "|");
		const result = withEvenSyllableSplits([timed, split], [0, 1], 1, "|");
		expect(result?.[0].tracks[0].syllables.map((s) => [s.text, s.begin, s.end])).toEqual([
			["a", 0, 1],
			["b", 1, 2],
			["cd", 2, 4],
			["ef", 5, 7],
			["gh", 7, 9],
			["i", undefined, undefined],
			["j", undefined, undefined],
		]);
	});
});
