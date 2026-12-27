import { expect, it } from "vitest";
import { instanceStart, instancesInLineOrder, timeRangeResolver } from "./group-shared-timing";
import { sharedTimingSuggestions } from "./group-shared-timing-suggestions";
import { type LineFields, lineFromFields } from "./line-from-fields";

it("counts changed repeats once per group and keeps detached repeats in instance numbers", () => {
	const groups = ["b", "a"].map((id) => ({ id, label: id, color: "blue", templateVersion: 1 }));
	const row = (id: string, groupId: string, instanceIdx: number, fields: Partial<LineFields> = {}) =>
		lineFromFields({ id, groupId, instanceIdx, templateLineIdx: 0, agentId: "v1", text: "row", ...fields }, "|");
	const lines = [
		row("a0", "a", 0, { detached: true }),
		row("a1", "a", 1, { begin: 1, end: 2 }),
		row("b0", "b", 0, { begin: 2, end: 3 }),
		row("a2", "a", 2, { begin: 3, end: 5 }),
		row("b1", "b", 1),
		row("a3", "a", 3),
	];
	expect(sharedTimingSuggestions(lines, groups, "|")).toMatchObject([
		{ groupId: "b", sourceName: "b 1", changingCount: 1, replacedCount: 0 },
		{ groupId: "a", sourceName: "a 2", changingCount: 2, replacedCount: 1 },
	]);
});

it("reads replacement rows and new instance membership on each call", () => {
	const group = { id: "g", label: "g", color: "blue", templateVersion: 1, sharesTiming: true as const };
	const row = (id: string, instanceIdx: number, begin: number) =>
		lineFromFields(
			{ id, groupId: "g", instanceIdx, templateLineIdx: 0, agentId: "v", text: "a", begin, end: begin + 1 },
			"|",
		);
	const lines = [row("a", 0, 1), row("b", 1, 5)];
	const range = timeRangeResolver(lines, [group], 15);
	expect(range(lines[0]).max).toBe(11);
	lines[1] = row("b", 1, 10);
	expect(instanceStart(lines, "g", 1)).toBe(10);
	expect(range(lines[1]).min).toBe(9);
	expect(timeRangeResolver(lines, [group], 15)(lines[0]).max).toBe(6);
	lines[1].detached = true;
	expect(instancesInLineOrder(lines, "g")).toEqual([0]);
	expect(timeRangeResolver(lines, [group], 15)(lines[0]).max).toBe(15);
});
