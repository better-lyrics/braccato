import { expect, it } from "vitest";
import { withCopiesInSong } from "./group-copies-in-song";
import { docFromFlatLines } from "./group-doc-from-flat-lines";
import { flattenBody } from "./group-flatten";
import { foldLines } from "./group-fold";
import { readInstance } from "./group-read-instance";
import { toTemplateLine } from "./group-template-line";
import { lineFromFields } from "./line-from-fields";

function repeat(instanceIdx: number, begin: number, end: number) {
	return lineFromFields(
		{
			id: `l${instanceIdx}`,
			groupId: "g",
			instanceIdx,
			templateLineIdx: 0,
			agentId: "v1",
			text: "a",
			words: [{ id: `w${instanceIdx}`, text: "a", sep: "", joinsNext: false, begin, end }],
			backgroundText: "b",
			backgroundBegin: 10 * instanceIdx,
			backgroundEnd: 10 * instanceIdx + 2,
		},
		"|",
	);
}

it("accepts a millisecond of drift and keeps larger differences under the template ids", () => {
	const template = [toTemplateLine(repeat(0, 0.5, 1), 0, 0)];
	const aligned = readInstance("g", 1, [repeat(1, 10.5, 11.001)], template, 10);
	expect(aligned.at).toBe(10);
	expect(aligned.ids?.[0].w0).toBe("w1");
	const shifted = readInstance("g", 1, [repeat(1, 10.5, 11.002)], template, 10);
	expect(shifted.ownTiming).toEqual({ tracks: { "l0:bg": [10, 12] }, syllables: { w0: [10.5, 11.002] } });
});

it("fits both ends of reversed spans and refuses a copy shifted onto another instance", () => {
	const source = repeat(0, 0.5, 1);
	const copy = repeat(1, 14, 11);
	const copied = new Set(["g:1"]);
	const fitted = withCopiesInSong([source, copy], copied, 12);
	expect(fitted?.[0]).toBe(source);
	expect(fitted?.[1].tracks[0].syllables[0]).toMatchObject({ begin: 12, end: 9 });
	expect(fitted?.[1].tracks[1]).toMatchObject({ begin: 8, end: 10 });
	expect(withCopiesInSong([source, copy], copied, 5)).toBeNull();
});

// Two interleaved instances of the same two slots, ten seconds apart.
function row(index: number, duration = 1) {
	return {
		...repeat(index, index * 10 + 0.5, index * 10 + duration),
		instanceIdx: index % 2,
		templateLineIdx: Math.floor(index / 2),
	};
}

it("keeps instance ids and independent times when a previously aligned template changes", () => {
	const lines = [row(1), row(3)];
	const template = [toTemplateLine(row(0), 0, 0), toTemplateLine(row(2), 1, 0)];
	expect(readInstance("g", 1, lines, template, 10).at).toBe(10);
	const changed = template.with(1, toTemplateLine(row(2, 1.25), 1, 0));
	const own = readInstance("g", 1, lines, changed, 10);
	expect(own.ownTiming?.syllables).toEqual({ w0: [10.5, 11], w2: [30.5, 31] });
	expect([own.ids?.[0].w0, own.ids?.[1].w2]).toEqual(["w1", "w3"]);
	expect(readInstance("g", 1, lines, template, 10).at).toBe(10);
});

it("copies all changed slots from the earliest instance even when touched in reverse order", () => {
	const doc = docFromFlatLines([row(0), row(1), row(2), row(3)], "|");
	const after = [row(0, 1.25), row(1, 1.5), row(2, 1.25), row(3, 1.5)];
	const folded = foldLines({
		doc,
		after,
		touched: ["l3", "l2", "l1", "l0"],
		groups: [{ id: "g", label: "a", color: "red", templateVersion: 1, sharesTiming: true }],
		copiesSharedTiming: true,
		carriesTemplateEdits: true,
		songEnd: 40,
		splitChar: "|",
	});
	const ends = (line: ReturnType<typeof repeat>) => line.tracks[0].syllables[0].end;
	expect(folded.lines.map(ends)).toEqual([1.25, 11.25, 21.25, 31.25]);
	expect(folded.doc.templates.g.map(ends)).toEqual([1.25, 21.25]);
	expect(after.map(ends)).toEqual([1.25, 11.5, 21.25, 31.5]);
});

it("moves unchanged lines to the new anchor when the first slot leaves an instance", () => {
	const lines = [row(1), row(3)];
	const begin = (lines: ReturnType<typeof row>[]) =>
		docFromFlatLines(lines, "|").templates.g.at(-1)?.tracks[0].syllables[0].begin;
	expect(begin(lines)).toBe(20.5);
	expect(begin(lines.slice(1))).toBe(0.5);
	expect(begin(lines)).toBe(20.5);
});

it("reopens edits made to existing rows and their syllables", () => {
	const rows = [row(0), row(1)];
	const reopen = () => flattenBody(structuredClone(docFromFlatLines(rows, "|")));
	expect(reopen()).toEqual(rows);
	rows[1].tracks = [{ ...rows[1].tracks[0], agentId: "v2" }, rows[1].tracks[1]!];
	expect(reopen()).toEqual(rows);
	rows[1].tracks = row(1).tracks;
	rows[1].tracks[0].syllables[0].text = "new";
	expect(reopen()).toEqual(rows);
	rows[0].tracks[0].syllables[0].text = "new";
	expect(reopen()).toEqual(rows);
	rows[1].languages = { heldReadings: { main: { w1: { text: "reading" } } } };
	expect(reopen()).toEqual(rows);
});

it("uses the current contents when a caller replaces a slot in place", () => {
	const lines = [row(1)];
	const template = [toTemplateLine(row(0), 0, 0)];
	expect(readInstance("g", 1, lines, template, 10).at).toBe(10);
	template[0] = toTemplateLine(row(0, 1.25), 0, 0);
	expect(readInstance("g", 1, lines, template, 10).ownTiming?.syllables).toEqual({ w0: [10.5, 11] });
});
