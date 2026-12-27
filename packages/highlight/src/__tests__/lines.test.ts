import { describe, expect, it } from "vitest";
import { changedRange, lineText, sameRanges, splitLines } from "../lines.js";
import { tokenize } from "../tokenize.js";
import type { Token } from "../types.js";

const texts = (lines: Token[][]) => lines.map((line) => line.map((t) => t.text).join(""));

describe("splitLines", () => {
	it("ends each line after its newline", () => {
		expect(texts(splitLines(tokenize("[00:01.00]a\n[00:02.00]b", "lrc")))).toEqual(["[00:01.00]a\n", "[00:02.00]b"]);
	});

	it("splits a token that spans several lines and keeps its type", () => {
		const lines = splitLines([{ type: "comment", text: "<!--a\nb\nc-->" }]);
		expect(lines).toEqual([
			[{ type: "comment", text: "<!--a\n" }],
			[{ type: "comment", text: "b\n" }],
			[{ type: "comment", text: "c-->" }],
		]);
	});

	describe("edge cases", () => {
		it("returns no lines for no tokens", () => {
			expect(splitLines([])).toEqual([]);
		});

		it("adds no empty line after a final newline", () => {
			expect(texts(splitLines([{ type: "text", text: "a\n" }]))).toEqual(["a\n"]);
		});

		it("keeps blank lines", () => {
			expect(texts(splitLines([{ type: "text", text: "\n\n" }]))).toEqual(["\n", "\n"]);
		});

		it("keeps CRLF together on one line", () => {
			expect(texts(splitLines([{ type: "text", text: "a\r\nb" }]))).toEqual(["a\r\n", "b"]);
		});
	});

	describe("invariants", () => {
		it("concatenates back to the input", () => {
			const src = '<tt>\n<body>\r\n<p begin="1">a\nb</p>\n\n<!--x\ny-->\n</body></tt>\n';
			expect(texts(splitLines(tokenize(src, "ttml"))).join("")).toBe(src);
		});

		it("does not mutate the tokens it splits", () => {
			const tokens: Token[] = [{ type: "text", text: "a\nb" }];
			splitLines(tokens);
			expect(tokens).toEqual([{ type: "text", text: "a\nb" }]);
		});
	});
});

describe("changedRange", () => {
	it("finds a single changed line", () => {
		expect(changedRange(["a", "b", "c"], ["a", "B", "c"])).toEqual({ start: 1, prevEnd: 2, nextEnd: 2 });
	});

	it("finds inserted and removed lines", () => {
		expect(changedRange(["a", "c"], ["a", "b", "c"])).toEqual({ start: 1, prevEnd: 1, nextEnd: 2 });
		expect(changedRange(["a", "b", "c"], ["a", "c"])).toEqual({ start: 1, prevEnd: 2, nextEnd: 1 });
	});

	it("includes the previous last row when a newline is appended", () => {
		expect(changedRange(["a"], ["a\n", " "])).toEqual({ start: 0, prevEnd: 1, nextEnd: 2 });
	});

	describe("edge cases", () => {
		it("reports nothing changed for equal lines", () => {
			expect(changedRange(["a", "b"], ["a", "b"])).toEqual({ start: 2, prevEnd: 2, nextEnd: 2 });
		});

		it("never lets prefix and suffix overlap on repeated lines", () => {
			expect(changedRange(["a", "a"], ["a", "a", "a"])).toEqual({ start: 2, prevEnd: 2, nextEnd: 3 });
			expect(changedRange(["a", "a", "a"], ["a"])).toEqual({ start: 1, prevEnd: 3, nextEnd: 1 });
		});

		it("handles empty sides", () => {
			expect(changedRange([], ["a"])).toEqual({ start: 0, prevEnd: 0, nextEnd: 1 });
			expect(changedRange(["a"], [])).toEqual({ start: 0, prevEnd: 1, nextEnd: 0 });
		});

		it("distinguishes joined rows from the same text split across rows", () => {
			expect(changedRange(["a\n", "b"], ["ab"])).toEqual({ start: 0, prevEnd: 2, nextEnd: 1 });
		});
	});

	describe("performance", () => {
		it("stays linear on a 1 MB document", () => {
			const src = '<p begin="00:01.000" end="00:02.000"><span begin="1" end="2">word</span></p>\n'.repeat(13_000);
			const prev = src.split("\n");
			const edited = `${src.slice(0, src.length / 2)}x${src.slice(src.length / 2)}`;
			const started = performance.now();
			const range = changedRange(prev, edited.split("\n"));
			expect(performance.now() - started).toBeLessThan(1000);
			expect(range.nextEnd - range.start).toBe(1);
		});
	});
});

describe("lineText", () => {
	it("joins the text of a line's tokens", () => {
		expect(
			lineText([
				{ type: "punct", text: "[" },
				{ type: "timestamp", text: "00:01.00" },
				{ type: "text", text: "a\n" },
			]),
		).toBe("[00:01.00a\n");
	});

	it("is empty for no tokens", () => {
		expect(lineText([])).toBe("");
	});
});

describe("sameRanges", () => {
	const t = (type: Token["type"], text: string): Token => ({ type, text });

	it("compares types and offsets, allowing changes to the text at the same offsets", () => {
		expect(sameRanges([t("timestamp", "1s")], [t("timestamp", "2s")])).toBe(true);
		expect(sameRanges([t("text", "a")], [t("bgText", "a")])).toBe(false);
		expect(sameRanges([t("timestamp", "1s")], [t("timestamp", "20s")])).toBe(false);
		expect(sameRanges([t("text", "a")], [t("text", "longer")])).toBe(true);
	});

	describe("edge cases", () => {
		it("tells lines that split the same text differently apart", () => {
			expect(sameRanges([t("text", "ab")], [t("text", "a"), t("text", "b")])).toBe(false);
		});

		it("treats two empty lines as the same", () => {
			expect(sameRanges([], [])).toBe(true);
		});
	});
});
