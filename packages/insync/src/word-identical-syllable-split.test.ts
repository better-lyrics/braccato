import { expect, it } from "vitest";
import { lineFromFields } from "./line-from-fields";
import { fieldWords } from "./line-track";
import { applySyllableSplitToLines } from "./word-identical-syllable-split";

it("splits several matches on both tracks without shifting later targets or losing untouched readings", () => {
	const first = { id: "a", text: "ab", sep: " ", joinsNext: false, begin: 0, end: 1 };
	const middle = { ...first, id: "b", text: "cd", begin: 1, end: 2 };
	const last = { ...first, id: "c", text: "AB", begin: 2, end: 3 };
	const line = lineFromFields(
		{
			id: "row",
			agentId: "v",
			text: "",
			words: [first, middle, last],
			backgroundWords: [first, last],
			backgroundTextSource: "extraction",
			languages: { heldReadings: { main: { a: { text: "a" }, b: { text: "b" } } } },
		},
		"|",
	);
	const [edited] = applySyllableSplitToLines([line], { lineId: "row", type: "word", wordIndex: 2 }, [1], true, "|");
	const words = fieldWords(edited, "words")!;
	expect(words.map((word) => word.text)).toEqual(["a", "b", "cd", "A", "B"]);
	expect(words[2]).toBe(middle);
	expect(words[3].id).toBe("c");
	expect(fieldWords(edited, "backgroundWords")?.map((word) => word.text)).toEqual(["a", "b", "A", "B"]);
	expect(edited.tracks[1]?.source).toBe("manual");
	expect(edited.languages?.heldReadings?.main).toEqual({ b: { text: "b" } });
	expect(fieldWords(line, "words")).toHaveLength(3);
});
