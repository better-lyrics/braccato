import { expect, it } from "vitest";
import type { LyricLine } from "./line";
import { type ExplicitTarget, applyMarkWordsExplicit, applyMergeSyllableGroup } from "./line-word-track-edits";

const first = { id: "a", begin: 0, end: 1, text: "a", sep: "", joinsNext: true };
const second = { id: "b", begin: 1, end: 2, text: "b", sep: " ", joinsNext: false };
const tail = { id: "c", text: "c", sep: "", joinsNext: false };
const main = { id: "m", role: "main" as const, agentId: "v", syllables: [first, second, tail] };
const line: LyricLine = {
	id: "l",
	tracks: [main, { role: "bg", id: "bg", source: "extraction", syllables: [first, second] }],
};
const target: ExplicitTarget = { lineId: "l", field: "words", wordIndex: 1 };

it("marks each whole word on both tracks, preserving untouched lines and untimed tails", () => {
	const other = { ...line, id: "other" };
	const targets: ExplicitTarget[] = [target, { ...target, field: "backgroundWords" }, target];
	const changed = applyMarkWordsExplicit([line, other], targets, true, "|")!;
	expect(changed[1]).toBe(other);
	const [words, bg] = changed[0].tracks;
	expect(words.syllables.map((word) => word.explicit)).toEqual([true, true, undefined]);
	expect(words.syllables[2]).toBe(tail);
	expect(bg?.source).toBe("manual");
	expect(bg?.syllables.every((word) => word.explicit)).toBe(true);
	expect(applyMarkWordsExplicit(changed, targets, true, "|")).toBeNull();
	expect(applyMarkWordsExplicit(changed, targets, false, "|")![0].tracks[0]).toStrictEqual(main);
});

it("takes the last matching line's words while keeping each duplicate's own untimed tail", () => {
	const joined = { ...second, joinsNext: true, sep: "" };
	const source: LyricLine = { id: "l", tracks: [{ ...main, syllables: [first, joined, tail] }] };
	const duplicate: LyricLine = { id: "l", tracks: [{ ...main, syllables: [{ ...tail, id: "d" }] }] };
	const [edited] = applyMarkWordsExplicit([duplicate, source], [target], true, "|")!;
	expect(edited.tracks[0].syllables[1]).toEqual({ ...joined, explicit: true });
	expect(edited.tracks[0].syllables[2].id).toBe("d");
});

it("only merges touched groups and keeps an unselected background track by reference", () => {
	const [merged] = applyMergeSyllableGroup([line], "l", "words", [1], "|")!;
	expect(merged.tracks[0].syllables).toEqual([{ ...second, id: "a", text: "ab", begin: 0 }, tail]);
	expect(merged.tracks[1]).toBe(line.tracks[1]);
	expect(applyMergeSyllableGroup([merged], "l", "words", [0], "|")).toBeNull();
});
