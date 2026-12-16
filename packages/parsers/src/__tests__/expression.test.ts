import { expect, it } from "vitest";
import { EXPRESSION_NS } from "../expression.js";
import { parseTTMLContent } from "../ttml.js";

it("resolves timed expression attributes by URI and drops only invalid channels", () => {
	const xml = `<tt xmlns:a="${EXPRESSION_NS}"><body><div><p begin="1s" end="5s"><span begin="1s" end="2s" a:intensity="0:0 .5:1 1:0" a:pitch="-4" a:stretch="1.2">A</span><span begin="2s" end="3s" xmlns:a="other" a:pitch="3">B</span><span begin="3s" end="5s" a:emphasis=".5:1 .4:0" a:stretch=".7">C</span></p></div></body></tt>`;
	const parts = parseTTMLContent(xml).lyrics.find((l) => l.parts?.length)?.parts;
	expect(parts?.map((p) => p.expression)).toEqual([
		{
			intensity: [
				[0, 0],
				[0.5, 1],
				[1, 0],
			],
			pitch: [[0, -4]],
		},
		undefined,
		{ stretch: [[0, 0.7]] },
	]);
});
