import { expect, it } from "vitest";
import { lineFromFields } from "./line-from-fields";
import { partitionNudgeSelections, shiftSelectionsTogether } from "./selection-nudge";

it("moves a joined background run once and clamps both tracks to the tighter edge", () => {
	const line = lineFromFields(
		{
			id: "row",
			agentId: "v1",
			text: "main",
			begin: 0.25,
			end: 2.5,
			backgroundText: "ab c",
			backgroundWords: [
				{ id: "a", text: "a", sep: "", joinsNext: true, begin: 0.5, end: 0.75 },
				{ id: "b", text: "b", sep: " ", joinsNext: false, begin: 1, end: 1.25 },
				{ id: "c", text: "c", sep: "", joinsNext: false, begin: 1.5, end: 1.75 },
			],
		},
		"|",
	);
	const lines = [line];
	const selections = partitionNudgeSelections(
		lines,
		[
			{ lineId: "row", type: "bg", wordIndex: 1 },
			{ lineId: "row", type: "bg", wordIndex: 8 },
			{ lineId: "missing", type: "word", wordIndex: 1 },
			{ lineId: "row", type: "word", wordIndex: 0 },
			{ lineId: "row", type: "bg", wordIndex: 0 },
		],
		"|",
	);
	expect(selections.wordSynced.map((word) => word.wordIndex)).toEqual([0, 1]);
	for (const delta of [-1, 1]) {
		const shifted = shiftSelectionsTogether(lines, selections, delta, () => ({ min: 0, max: 3 }), "|");
		const amount = delta * 0.25;
		expect(shifted.appliedDelta).toBe(amount);
		expect(shifted.updates).toMatchObject([
			{
				id: "row",
				updates: {
					tracks: [
						{ begin: 0.25 + amount, end: 2.5 + amount },
						{ source: "manual", syllables: [{ begin: 0.5 + amount }, { end: 1.25 + amount }, { begin: 1.5 }] },
					],
				},
			},
		]);
	}
});

it("keeps a fractional position within a joined run when partitioning a nudge", () => {
	const words = ["a", "b", "c"].map((text, index) => ({
		id: text,
		text,
		sep: "",
		joinsNext: index === 0,
		begin: index + 1,
		end: index + 1.5,
	}));
	const line = lineFromFields({ id: "a", agentId: "v1", text: "abc", words }, "|");
	const selected = [0.5, 0, 1.5].map((wordIndex) => ({ lineId: "a", type: "word" as const, wordIndex }));
	const partition = partitionNudgeSelections([line], selected, "|");
	expect(partition.wordSynced.map((item) => item.wordIndex)).toEqual([0, 0.5, 1, 1.5]);
	const shifted = shiftSelectionsTogether([line], partition, -0.25, () => ({ min: 0, max: 6 }), "|");
	expect(shifted.updates[0].updates.tracks?.[0].syllables.map((word) => word.begin)).toEqual([0.75, 1.75, 3]);
});
