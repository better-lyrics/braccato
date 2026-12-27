import { expect, it } from "vitest";
import { barePair, framedPair } from "./background-vocal-brackets";

const words = ["(a", "b,", "c", "d)"].map((text, i) => ({
	id: String(i),
	text,
	sep: i === 3 ? "" : " ",
	joinsNext: false,
}));

it("passes a removed comma to its predecessor and marks both sides of a displaced syllable", () => {
	const pair = barePair(words, "comma");
	const [a, b, c, d] = pair.syllables;
	expect(framedPair([a, c, d], pair, new Set()).map((w) => w.text)).toEqual(["(a,", "c", "d)"]);
	expect(framedPair([a, c, b, d], pair, new Set([b.id])).map((w) => w.text)).toEqual(["(a,", "c,", "b,", "d)"]);
	expect(words.map((w) => w.text)).toEqual(["(a", "b,", "c", "d)"]);
});

it("keeps literal commas and shares inner syllables in a space-separated pair", () => {
	const pair = barePair(words, "space");
	const [a, b, c, d] = pair.syllables;
	const result = framedPair([a, c, b, d], pair, new Set([b.id]));
	expect(result.map((w) => w.text)).toEqual(["(a", "c", "b,", "d)"]);
	expect(result[2]).toBe(words[1]);
});
