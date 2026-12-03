import { describe, expect, it } from "vitest";
import { alternateMatchesMainText } from "./language-alternate-visibility";
import { DEFAULT_SPLIT_CHARACTER } from "./split-character-text";

describe("alternateMatchesMainText", () => {
	it("matches case, punctuation, split markers, and whitespace like Better Lyrics", () => {
		expect(alternateMatchesMainText("SAME,   LINE!", "same| line", DEFAULT_SPLIT_CHARACTER)).toBe(true);
	});

	it("keeps visibly different text", () => {
		expect(alternateMatchesMainText("different line", "same line", DEFAULT_SPLIT_CHARACTER)).toBe(false);
	});
});
