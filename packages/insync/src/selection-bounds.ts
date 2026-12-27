import type { LyricLine } from "./line";
import type { SyllableAddress } from "./selection-model";
import { wordLookup } from "./selection-resolve";
import type { Bounds } from "./word-bounds";

// -- Functions ----------------------------------------------------------------

function selectionBounds(
	lines: readonly LyricLine[],
	selections: readonly SyllableAddress[],
	splitChar: string,
): Bounds | null {
	const wordAt = wordLookup(lines, splitChar);
	let begin = Number.POSITIVE_INFINITY;
	let end = Number.NEGATIVE_INFINITY;
	for (const selection of selections) {
		const word = wordAt(selection);
		if (!word) continue;
		begin = Math.min(begin, word.begin);
		end = Math.max(end, word.end);
	}
	return begin <= end ? { begin, end } : null;
}

// -- Exports ------------------------------------------------------------------

export { selectionBounds };
