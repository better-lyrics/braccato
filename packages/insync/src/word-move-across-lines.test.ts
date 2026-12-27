import { expect, it } from "vitest";
import { drawnSyllables } from "./line-drawn-track";
import { lineFromFields } from "./line-from-fields";
import { trackText } from "./line-text";
import { type WordMove, applyWordMoveAcrossLines } from "./word-move-across-lines";

const lines = ["a", "b", "c"].map((id) =>
	lineFromFields(
		{
			id,
			agentId: "v",
			text: `(${id} ${id} ${id})`,
			words: [`(${id}`, id, `${id})`].map((text, i) => ({
				id: id + i,
				text,
				sep: i === 2 ? "" : " ",
				joinsNext: false,
				begin: i,
				end: i + 1,
			})),
		},
		"|",
	),
);

function move(source: number, index: number, begin: number): WordMove {
	return {
		sourceLineId: lines[source].id,
		sourceWordIndex: index,
		sourceTrack: "word",
		targetLineId: "c",
		targetTrack: "bg",
		word: { ...drawnSyllables(lines[source], "main", "|")[index], begin, end: begin + 1 },
	};
}

const rangeOf = () => ({ min: 0, max: 12 });

it("frames interleaved sources once each and preserves the word ids in time order", () => {
	const moves = [move(0, 2, 4), move(1, 0, 5), move(0, 0, 3)];
	const result = applyWordMoveAcrossLines(lines, moves, rangeOf, "|", "comma");
	if (!result.ok) throw new Error(result.reject);
	expect(result.updates.map(({ updates }) => updates.tracks?.map((track) => trackText(track, "|")))).toEqual([
		["(a)"],
		["(b b)"],
		["(c c c)", "(a a, b)"],
	]);
	expect(result.updates[2].updates.tracks?.[1]?.syllables.map((s) => s.id)).toEqual(["a0", "a2", "b0"]);
});

it("checks unsorted incoming intervals against every earlier word after validating the destination", () => {
	const moves = [move(0, 0, 5), move(0, 1, 3), move(0, 2, 5.5)];
	expect(applyWordMoveAcrossLines(lines, moves, rangeOf, "|", "space")).toEqual({ ok: false, reject: "overlap" });
	const span = lineFromFields({ id: "c", text: "x", agentId: "v", begin: 0, end: 1 }, "|");
	moves.push({ ...move(1, 0, 7), targetTrack: "word" });
	expect(applyWordMoveAcrossLines([lines[0], lines[1], span], moves, rangeOf, "|", "space")).toEqual({
		ok: false,
		reject: "line-synced-target",
	});
});
