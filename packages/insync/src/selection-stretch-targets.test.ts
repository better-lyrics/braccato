import { expect, it } from "vitest";
import { lineFromFields } from "./line-from-fields";
import { stretchSelections } from "./selection-stretch";

it("clamps a stretch to the gap between selected runs in either direction", () => {
	const words = Array.from({ length: 5 }, (_, i) => ({
		id: String(i),
		text: "a",
		sep: " ",
		joinsNext: false,
		begin: 2 * i + 5,
		end: 2 * i + 6,
	}));
	const line = lineFromFields({ id: "row", text: "a a a a a", agentId: "v1", words }, "|");
	for (const anchor of ["start", "end"] as const) {
		const indices = anchor === "start" ? [2, 1, 4, 2] : [3, 0, 2, 3];
		const selected = indices.map((wordIndex) => ({ lineId: line.id, type: "word" as const, wordIndex }));
		const options = { anchor, minWordDuration: 0.01, rangeOf: () => ({ min: 0, max: 40 }) };
		expect(stretchSelections([line], selected, 2, options, "|").appliedFactor).toBeCloseTo(4 / 3);
	}
});
