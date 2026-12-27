import { expect, it } from "vitest";
import { lineFromFields } from "./line-from-fields";
import { currentInstanceFromSelection } from "./selection-instance";
import { lineWordSelections } from "./selection-line-selections";
import { partitionNudgeSelections, shiftLineSyncedRows } from "./selection-nudge";
import { liveAddresses, resolveAddresses } from "./selection-resolve";
import { resolveStretchTargets } from "./selection-stretch-targets";

it("resolves both tracks in selection order and drops only addresses lost after an edit", () => {
	const word = { id: "w", text: "x", sep: "", joinsNext: false, begin: 0, end: 1 };
	const lines = ["a", "b"].map((id, instanceIdx) =>
		lineFromFields(
			{
				id,
				agentId: "v",
				groupId: "g",
				instanceIdx,
				templateLineIdx: 0,
				text: "",
				words: [word],
				backgroundWords: [word],
			},
			"|",
		),
	);
	const [main, bg] = lineWordSelections(lines[0], "|");
	const [other] = lineWordSelections(lines[1], "|");
	const selected = [bg, main, other, main];
	expect(liveAddresses(lines, selected, "|")).toBe(selected);
	expect(currentInstanceFromSelection(lines, selected)).toBeNull();
	const sparse = new Array<typeof main>(4);
	sparse[1] = bg;
	sparse[3] = main;
	expect(resolveAddresses(lines, sparse, "|")).toEqual(resolveAddresses(lines, [bg, main], "|"));
	expect(liveAddresses(lines, sparse, "|")).toEqual([bg, main]);
	const stale = [main, { ...main, syllableId: "lost" }, main];
	expect(resolveAddresses(lines, stale, "|")).toEqual(resolveAddresses(lines, [main, main], "|"));
	const flipped = resolveAddresses(lines.toReversed(), selected, "|");
	expect(flipped.map((item) => [item.lineIndex, item.type])).toEqual([
		[1, "bg"],
		[1, "word"],
		[0, "word"],
		[1, "word"],
	]);
	const kept = liveAddresses(lines.slice(0, 1), selected, "|");
	expect(kept).toEqual([bg, main, main]);
	expect(currentInstanceFromSelection(lines, kept)).toEqual({ groupId: "g", instanceIdx: 0 });
});

it("reads the current last matching instance when a caller changes rows in place", () => {
	const a = lineFromFields({ id: "a", agentId: "v", groupId: "g", instanceIdx: 0, text: "" }, "|");
	const b = { ...a, id: "b", instanceIdx: 1 };
	const rows = [a, b];
	const selected = [{ lineId: "a" }];
	expect(currentInstanceFromSelection(rows, selected)?.instanceIdx).toBe(0);
	rows.reverse();
	expect(currentInstanceFromSelection(rows, selected)?.instanceIdx).toBe(0);
	rows.push({ ...a, instanceIdx: 2 });
	expect(currentInstanceFromSelection(rows, selected)?.instanceIdx).toBe(2);
	rows[2] = b;
	expect(currentInstanceFromSelection(rows, selected)?.instanceIdx).toBe(0);
	rows[2] = { ...a, instanceIdx: 3 };
	expect(currentInstanceFromSelection(rows, selected.concat(selected, selected))?.instanceIdx).toBe(3);
});

it("targets the current row after in-place edits, reorders and undo", () => {
	const row = (id: string, begin: number) =>
		lineFromFields({ id, agentId: "v1", text: id, begin, end: begin + 1 }, "|");
	const rows = [row("a", 1), row("b", 2)];
	const selected = [{ lineId: "a", type: "word" as const, wordIndex: 0 }];
	const several = selected.concat(selected, selected);
	const [address] = lineWordSelections(rows[0], "|");
	const check = (index: number) => {
		const result = shiftLineSyncedRows(rows, selected, 1, () => ({ min: 0, max: 20 }));
		expect(result.updates).toMatchObject([
			{ id: "a", updates: { tracks: [{ begin: rows[index].tracks[0].begin! + 1 }] } },
		]);
		expect(resolveStretchTargets(rows, several, "|")?.lineSynced[0].line).toBe(rows[index]);
		expect(resolveAddresses(rows, [address], "|")[0].lineIndex).toBe(index);
	};
	check(0);
	rows.reverse();
	check(1);
	rows.push(row("a", 4));
	check(2);
	rows[2] = row("c", 5);
	check(1);
	rows[2] = row("a", 6);
	check(2);
	rows[2] = row("c", 5);
	check(1);
	rows[1] = rows[0];
	expect(partitionNudgeSelections(rows, selected, "|").lineSynced).toEqual([]);
	expect(liveAddresses(rows, [address], "|")).toEqual([]);
});

it("rechecks ids edited on a syllable without replacing its track", () => {
	const word = { id: "w", text: "x", sep: "", joinsNext: false, begin: 0, end: 1 };
	const line = lineFromFields({ id: "a", agentId: "v", text: "x", words: [word] }, "|");
	const [before] = lineWordSelections(line, "|");
	const rows = [line];
	expect(liveAddresses(rows, [before], "|")).toEqual([before]);
	line.tracks[0].syllables[0].id = "edited";
	const after = { ...before, syllableId: "edited" };
	expect(liveAddresses(rows, [before, after], "|")).toEqual([after]);
});
