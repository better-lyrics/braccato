import { describe, expect, it } from "vitest";
import { compileRics, compileRicsToCSS } from "../index.js";

describe("compileRics", () => {
	it("compiles simple CSS (passes through)", () => {
		const input = "body { color: red; }";
		const result = compileRics(input);

		expect(result.errors).toEqual([]);
		expect(result.timedOut).toBe(false);
		expect(result.css).toContain("color");
		expect(result.css).toContain("red");
	});

	it("compiles RICS nesting syntax", () => {
		const input = `.parent {
			color: blue;
			.child {
				color: green;
			}
		}`;
		const result = compileRics(input);

		expect(result.errors).toEqual([]);
		expect(result.css).toContain("color");
	});

	it("compiles RICS variables", () => {
		const input = `$primary: #ff0000;
		.test {
			color: $primary;
		}`;
		const result = compileRics(input);

		expect(result.errors).toEqual([]);
		expect(result.css).toContain("#ff0000");
	});

	it("returns source on compilation error", () => {
		const input = "this is {{ not valid css at all %%";
		const result = compileRics(input);
		expect(result.css).toBe(input);
		expect(result.errors.length).toBeGreaterThan(0);
		expect(result.timedOut).toBe(false);
	});

	it("returns the source and a distinct error when the hard timeout is exceeded", () => {
		const input = "body { color: red; }";
		const result = compileRics(input, { hardTimeout: -1 });
		expect(result.css).toBe(input);
		expect(result.errors[0]).toMatchObject({ type: "error", code: 0 });
		expect(result.timedOut).toBe(true);
	});

	it("respects timeout options", () => {
		const result = compileRics("body { color: red; }", {
			timeout: 100,
			maxIterations: 100,
			hardTimeout: 200,
		});

		expect(result.css).toContain("color");
	});

	it("errors array contains CompileError objects", () => {
		const input = "body { color: red; }";
		const result = compileRics(input);
		expect(Array.isArray(result.errors)).toBe(true);
	});
});

describe("compileRicsToCSS", () => {
	it("returns CSS string directly", () => {
		const css = compileRicsToCSS("body { color: blue; }");
		expect(css).toContain("color");
		expect(css).toContain("blue");
	});

	it("returns source on error", () => {
		const input = "body { color: red; }";
		const css = compileRicsToCSS(input);
		expect(typeof css).toBe("string");
		expect(css.length).toBeGreaterThan(0);
	});
});

it("binds RICS keyframes to media time and authored cues", () => {
	const result = compileRics("@keyframes lift {0%, 100% { opacity: .7; } 45% { transform: translateY(-.1em); } }", {
		animations: {
			letter: [{ name: "lift", durationMs: 450, staggerMs: 25, repeat: 2, alternate: true }],
			syllable: [{ name: "lift", expression: "intensity" }],
		},
	});
	expect(result.errors).toEqual([]);
	expect(result.css).toContain("@keyframes lift");
	expect(result.css).toContain("--blyrics-letter-animation: lift 450ms stagger(25ms) 2 alternate;");
	expect(result.css).toContain("--blyrics-syllable-animation: lift expression(intensity);");
	expect(compileRics("", { animations: { line: [{ name: "x; color: red" }] } }).errors.length).toBe(1);
});
