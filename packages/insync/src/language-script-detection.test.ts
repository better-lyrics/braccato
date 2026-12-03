import { describe, expect, it } from "vitest";
import { containsNonLatin, detectNonLatinLanguage } from "./language-script-detection";

describe("non-Latin script detection", () => {
	it("detects Hangul inside a mostly Latin lyric line", () => {
		expect(containsNonLatin("걸음은 Like a dance")).toBe(true);
		expect(detectNonLatinLanguage("걸음은 Like a dance")).toBe("ko");
	});

	it("does not treat smart punctuation as non-Latin text", () => {
		expect(containsNonLatin("I don’t even know")).toBe(false);
		expect(detectNonLatinLanguage("I don’t even know")).toBeNull();
	});
});
