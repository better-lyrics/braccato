import { expect, it } from "vitest";
import { createInitialBgWords, distributeWordsInLine, evenlyTimedWords } from "./lyric-words";
import { withoutWordIds } from "./word-id";

it("preserves joins and normalizes the spaces when seeding words with either timing rule", () => {
	const text = "  a||b\u3000cd  ";
	const even = evenlyTimedWords(text, 1, 4, "|");
	const weighted = createInitialBgWords(text, 1, 7, "|", 5);
	expect(withoutWordIds(even)).toEqual([
		{ text: "a", begin: 1, end: 2, sep: "", joinsNext: true },
		{ text: "b", begin: 2, end: 3, sep: " ", joinsNext: false },
		{ text: "cd", begin: 3, end: 4, sep: "", joinsNext: false },
	]);
	expect(weighted.map((word) => word.end)).toEqual([2, 3, 5]);
	expect(withoutWordIds(weighted)).toEqual(withoutWordIds(distributeWordsInLine(text, 1, 5, "|")));
	expect(createInitialBgWords(text, 0, 0.002, "|")).toEqual([]);
});
