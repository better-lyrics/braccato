import { expect, it } from "vitest";
import type { LinkGroup } from "./group";
import { firstFullyTimedInstance, timeRangeResolver } from "./group-shared-timing";
import { type LineFields, lineFromFields } from "./line-from-fields";
import { foldedLineIds } from "./sync-folded-lines";
import { sharedAnchorAt } from "./sync-shared-anchor";
import { skippedSharedInstances } from "./sync-skipped-instances";

const group: LinkGroup = {
	id: "g",
	label: "G",
	color: "red",
	templateVersion: 1,
	sharesTiming: true,
	ownTimingInstances: [1],
};

function line(id: string, instanceIdx: number, fields: Partial<LineFields> = {}) {
	return lineFromFields({ id, agentId: "v1", text: id, groupId: group.id, instanceIdx, ...fields }, "|");
}

it("lets only unplaced repeats use a later timing source", () => {
	const lines = [
		line("own", 1, { begin: 0, end: 1 }),
		line("early", 3, { backgroundText: "bg", backgroundBegin: 1, backgroundEnd: 2 }),
		line("waiting", 9),
		line("tail", 9),
		line("source", 7, { begin: 4, end: 5 }),
	];
	expect([...foldedLineIds(lines, [group], { lineIndex: 2, wordIndex: 0 }, "|")]).toEqual(["tail"]);
	expect(skippedSharedInstances(lines, [group], "|")).toEqual([]);
});

it("orders interleaved repeats by first attached line and resumes at the next outside lyric", () => {
	const lines = [
		line("blank", 7, { text: "" }),
		line("anchor", 4, { begin: 1, end: 2 }),
		line("source", 7, { begin: 2, end: 3 }),
		line("detached", 4, { detached: true }),
		line("last", 4),
	];
	const cursor = { lineIndex: 1, wordIndex: 0 };
	expect(sharedAnchorAt(lines, [group], cursor, "|")).toEqual({ groupId: "g", instanceIdx: 4, resumeLineIndex: 2 });
	expect(skippedSharedInstances(lines, [group], "|")).toEqual([
		{
			groupId: "g",
			instanceIdx: 4,
			lineIds: ["anchor", "last"],
			syncableLineCount: 2,
			firstLineIndex: 1,
			lastLineIndex: 4,
		},
	]);
	expect([...foldedLineIds(lines, [group], cursor, "|")]).toEqual(["last"]);
	expect([...foldedLineIds(lines, [group], { lineIndex: 4, wordIndex: 0 }, "|")]).toEqual([]);
});

it("prefers word timing and limits shifts using only common slots in shared repeats", () => {
	const lines = [
		line("extra", 0, { templateLineIdx: 0, begin: 1, end: 2 }),
		line("a", 0, {
			templateLineIdx: 1,
			begin: 4,
			end: 5,
			backgroundText: "bg",
			backgroundBegin: 3.5,
			backgroundEnd: 4,
		}),
		line("own", 1, { templateLineIdx: 1, begin: 22, end: 23 }),
		line("b", 2, {
			templateLineIdx: 1,
			words: [{ id: "w", text: "b", sep: "", joinsNext: false, begin: 10, end: 11 }],
		}),
	];
	expect(firstFullyTimedInstance(lines, group.id, [0, 2], "|")).toBe(2);
	const range = timeRangeResolver(lines, [group], 25);
	expect(range(lines[1])).toEqual({ min: 0, max: 18.5 });
	expect(range(lines[3])).toEqual({ min: 6.5, max: 25 });
});

it("does not use an invalid instance number as a shared timing source", () => {
	const lines = [line("bad", Number.NaN, { begin: 0, end: 1 }), line("next", 3, { begin: 2, end: 3 })];
	expect(firstFullyTimedInstance(lines, "g", [Number.NaN, 3], "|")).toBe(3);
	expect(sharedAnchorAt(lines, [group], { lineIndex: 1, wordIndex: 0 }, "|")).toBeNull();
	expect(skippedSharedInstances(lines, [group], "|")).toEqual([]);
});
