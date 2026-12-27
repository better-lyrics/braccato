import { expect, it } from "vitest";
import { drawnSyllables } from "../line-drawn-track";
import { lineFromFields } from "../line-from-fields";
import type { SyllableAddress } from "../selection-model";
import type { CommandContext } from "./command";
import { duplicateWords, moveWordsAcrossLines } from "./word-moves";

const context: CommandContext = {
	splitChar: "|",
	shareTimingInNewGroups: false,
	backgroundSeparator: "space",
	newId: () => "unused",
	songEnd: 20,
};

const lines = ["a", "b"].map((id) =>
	lineFromFields(
		{
			id,
			agentId: "v",
			text: "x z",
			words: [{ id, text: "x", sep: " ", joinsNext: false, begin: 0, end: 1 }],
			backgroundWords: [{ id: `${id}bg`, text: "y", sep: "", joinsNext: false, begin: 2, end: 3 }],
			languages: { heldReadings: { main: { [id]: { text: id } }, bg: { [`${id}bg`]: { text: `${id}bg` } } } },
		},
		"|",
	),
);
const root = { lines, groups: [], agents: [], parts: [], passthrough: {} };
const main: SyllableAddress = { lineId: "a", type: "word", syllableId: "a" };
const background: SyllableAddress = { lineId: "a", type: "bg", syllableId: "abg" };
const other: SyllableAddress = { lineId: "b", type: "word", syllableId: "b" };

it("copies repeated selections with independent ids and carries readings on both sides", () => {
	const addresses = [main, other, background, main];
	const outcome = duplicateWords({ addresses, timeDelta: 4, duration: 20 }).run(root, context);
	if ("refused" in outcome) throw new Error(outcome.refused.reason);
	expect(outcome.touched).toEqual(["a", "b"]);
	const [line] = outcome.root.lines;
	const ids = drawnSyllables(line, "main", "|").map((word) => word.id);
	expect(new Set(ids).size).toBe(3);
	const held = line.languages?.heldReadings;
	expect(ids.map((id) => held?.main?.[id]?.text)).toEqual(["a", "a", "a"]);
	expect(Object.values(held?.bg ?? {}).map((piece) => piece.text)).toEqual(["abg", "abg"]);
	expect(line.tracks[0].syllables.at(-1)?.text).toBe("z");
});

it("moves readings from both source tracks onto one destination and ignores selections on other lines", () => {
	const args = { addresses: [background, other, main], fromLineId: "a", targetLineId: "b", timeDelta: 4, duration: 20 };
	const outcome = moveWordsAcrossLines({ ...args, targetTrack: "bg" }).run(root, context);
	if ("refused" in outcome) throw new Error(outcome.refused.reason);
	expect(outcome.root.lines[1].languages?.heldReadings).toEqual({
		main: { b: { text: "b" } },
		bg: { bbg: { text: "bbg" }, a: { text: "a" }, abg: { text: "abg" } },
	});
});
