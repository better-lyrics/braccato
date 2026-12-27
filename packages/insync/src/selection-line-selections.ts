import type { LyricLine } from "./line";
import { drawnSyllables } from "./line-drawn-track";
import { trackRole } from "./line-track";
import type { SyllableAddress } from "./selection-model";
import { addressOf } from "./selection-resolve";

// -- Constants ----------------------------------------------------------------

const TRACKS = ["word", "bg"] as const;

// -- Functions ----------------------------------------------------------------

function lineWordSelections(line: LyricLine, splitChar: string): SyllableAddress[] {
	const selections: SyllableAddress[] = [];
	for (const type of TRACKS) {
		for (const word of drawnSyllables(line, trackRole(type), splitChar)) selections.push(addressOf(line, type, word));
	}
	return selections;
}

// -- Exports ------------------------------------------------------------------

export { lineWordSelections };
