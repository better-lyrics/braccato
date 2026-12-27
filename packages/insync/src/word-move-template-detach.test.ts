import { expect, it } from "vitest";
import { lineFromFields } from "./line-from-fields";
import { linesLeavingTheirTemplate } from "./word-move-template-detach";

it("detaches unpaired template slots once in instance order after direct cross-instance moves", () => {
	const lines = ["a", "b", "c", "d", "e", "f", "g"].map((id, i) =>
		lineFromFields(
			{
				id,
				text: id,
				agentId: "v",
				groupId: "group",
				instanceIdx: Math.floor(i / 2),
				templateLineIdx: i % 2,
				detached: id === "d" || id === "e",
			},
			"|",
		),
	);
	const pair = { sourceLineId: "a", targetLineId: "b" };
	const moves = [pair, pair, { sourceLineId: "g", targetLineId: "e" }, pair];
	const byId = new Map(lines.map((line) => [line.id, line]));
	expect([...linesLeavingTheirTemplate(lines, moves, byId)]).toEqual(["g", "c", "f"]);
});
