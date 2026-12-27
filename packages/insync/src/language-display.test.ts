import { expect, it } from "vitest";
import { getLanguageDisplayLine } from "./language-display";
import { lineFromFields } from "./line-from-fields";

it("keeps aligned labels while an untimed background suffix gets its own split labels", () => {
	const line = lineFromFields(
		{
			id: "l",
			agentId: "v",
			text: "x y",
			words: [
				{ id: "x", text: "x", sep: " ", joinsNext: false, begin: 0, end: 0.5 },
				{ id: "y", text: "y", sep: "", joinsNext: false, begin: 0.5, end: 1 },
			],
			backgroundText: "a\u3000b|c",
			backgroundWords: [{ id: "a", text: "a", sep: "\u3000", joinsNext: false, begin: 0.5, end: 0.8 }],
			languages: {
				transliteration: {
					language: "en",
					origin: "manual",
					sourceFingerprint: "source",
					main: { text: "ex  why" },
					bg: { text: "ay  bee-see" },
				},
			},
		},
		"|",
	);
	const displayed = getLanguageDisplayLine(line, "transliteration", "|");
	expect(displayed.wordTexts).toEqual(["ex  ", "why"]);
	expect(displayed.backgroundWordTexts).toEqual(["ay", "bee-", "see"]);
});
