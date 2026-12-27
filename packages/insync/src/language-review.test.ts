import { expect, it } from "vitest";
import { getLanguageReviewItems, withConfirmedPieces } from "./language-review";
import { lineFromFields } from "./line-from-fields";

it("keeps the original line index in review until both sides acknowledge the current text", () => {
	const empty = lineFromFields({ id: "empty", agentId: "v", text: "x" }, "|");
	const line = lineFromFields(
		{
			id: "both",
			agentId: "v",
			text: "a",
			backgroundText: "b",
			languages: {
				transliteration: {
					origin: "manual",
					language: "test",
					sourceFingerprint: "old",
					main: { text: "A" },
					bg: { text: "B" },
				},
			},
		},
		"|",
	);
	const main = { ...line, ...withConfirmedPieces(line, "words", undefined, "|") };
	expect(getLanguageReviewItems([empty, main], "|")).toEqual([
		{ lineId: "both", lineIndex: 1, text: "a", tracks: [{ kind: "transliteration", reasons: ["source-changed"] }] },
	]);
	const both = { ...main, ...withConfirmedPieces(main, "backgroundWords", undefined, "|") };
	expect(getLanguageReviewItems([empty, both], "|")).toEqual([]);
});
