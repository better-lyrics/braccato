import { expect, it } from "vitest";
import type { LyricLine } from "./line";
import { lineFromFields } from "./line-from-fields";
import { fieldWords } from "./line-track";
import { applyWordDeletion } from "./word-apply-word-deletion";

function row(id: string, instanceIdx: number, count = 3): LyricLine {
	const words = Array.from({ length: count }, (_, i) => ({
		id: id + i,
		text: "x",
		sep: " ",
		joinsNext: false,
		begin: i,
		end: i + 1,
	}));
	return lineFromFields(
		{
			id,
			instanceIdx,
			templateLineIdx: 0,
			groupId: "g",
			agentId: "v",
			text: "",
			words,
			backgroundWords: words.slice(0, 2),
		},
		"|",
	);
}

it("combines partial deletions across copies only for tracks of matching length", () => {
	const detached = { ...row("d", 3), detached: true };
	const otherSlot = { ...row("e", 0), templateLineIdx: 1 };
	const lines = [row("a", 0), row("b", 1), row("c", 2, 2), detached, otherSlot];
	const result = applyWordDeletion(
		lines,
		[
			{ lineId: "b", type: "word", wordIndex: 2 },
			{ lineId: "a", type: "word", wordIndex: 0 },
			{ lineId: "a", type: "bg", wordIndex: 1 },
		],
		"|",
	);
	expect(result.slice(0, 3).map((line) => fieldWords(line, "words")?.map((word) => word.id))).toEqual([
		["a1"],
		["b1"],
		["c0", "c1"],
	]);
	expect(fieldWords(result[2], "backgroundWords")?.map((word) => word.id)).toEqual(["c0"]);
	expect(result[2].tracks[1]?.source).toBe("manual");
	expect(result[3]).toBe(detached);
	expect(result[4]).toBe(otherSlot);
});

it("unlinks an emptied instance without spreading its deletion to the remaining copies", () => {
	const [empty, partial, copy] = applyWordDeletion(
		[row("a", 0, 1), row("b", 1, 1), row("c", 2, 1)],
		[
			{ lineId: "a", type: "word", wordIndex: 0 },
			{ lineId: "a", type: "bg", wordIndex: 0 },
			{ lineId: "b", type: "bg", wordIndex: 0 },
		],
		"|",
	);
	expect(empty.groupId).toBeUndefined();
	for (const line of [partial, copy]) {
		expect(line.groupId).toBe("g");
		expect(fieldWords(line, "words")).toHaveLength(1);
		expect(fieldWords(line, "backgroundWords")).toBeUndefined();
	}
});
