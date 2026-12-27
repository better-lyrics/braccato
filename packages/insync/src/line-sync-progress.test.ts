import { expect, it } from "vitest";
import { lineFromFields } from "./line-from-fields";
import { syncGaps } from "./line-sync-progress";
import { zeroLengthWordIssues } from "./line-zero-length-words";

it("reports both slots of a merged short word and counts the untimed suffix only in sync gaps", () => {
	const line = lineFromFields(
		{
			id: "l",
			agentId: "v",
			text: "x y z q",
			words: [
				{ id: "x", text: "x", sep: " ", joinsNext: false, begin: 0, end: 0.5 },
				{ id: "yz", text: "y z", sep: " ", joinsNext: false, begin: 0.5, end: 0.5001 },
			],
		},
		"|",
	);
	expect(syncGaps([line], "|")).toMatchObject([{ track: "main", timedSlots: 1, problemSlots: [1, 2, 3] }]);
	expect(zeroLengthWordIssues([line], "|")).toMatchObject([{ track: "main", count: 1, problemSlots: [1, 2] }]);
});
