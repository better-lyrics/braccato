import type { LanguagePiece } from "./language";
import type { PositionalPieces } from "./language-pieces";
import { splitTransliterationAtBoundaries } from "./language-transliteration-format";
import { distributeTiming } from "./syllable-utils";
import { splitSourceWord } from "./word-clone";
import type { WordTiming } from "./word-timing";

// -- Types --------------------------------------------------------------------

interface SplitOneWordParams {
	word: WordTiming;
	splitPoints: number[];
}

// -- Helpers ------------------------------------------------------------------

function splitParts(text: string, splitPoints: number[]) {
	const boundaries: number[] = [];
	for (const point of splitPoints.toSorted((a, b) => a - b)) {
		if (point > (boundaries.at(-1) ?? 0) && point < text.length) boundaries.push(point);
	}
	return splitTransliterationAtBoundaries(text, boundaries);
}

function splitWordIntoSyllables({ word, splitPoints }: SplitOneWordParams): WordTiming[] {
	const partitions = distributeTiming(word.text, splitPoints, word.begin, word.end);
	const newWords = splitSourceWord(word, partitions);
	if (word.sep && newWords.length > 0) {
		const last = newWords[newWords.length - 1];
		newWords[newWords.length - 1] = { ...last, sep: `${last.sep}${word.sep}` };
	}
	return newWords;
}

function splitSyllablePieces(
	piece: LanguagePiece | undefined,
	transliterationSplitPoints: number[] | undefined,
	count: number,
): PositionalPieces | undefined {
	if (count === 0) return undefined;
	const split =
		piece?.text && transliterationSplitPoints ? splitParts(piece.text.trim(), transliterationSplitPoints) : undefined;
	const pieces: (LanguagePiece | undefined)[] = split?.length === count ? split : new Array(count).fill(undefined);
	if (piece?.joinerAfter !== undefined) pieces[count - 1] = { ...pieces[count - 1], joinerAfter: piece.joinerAfter };
	return pieces.some(Boolean) ? pieces : undefined;
}

// -- Exports ------------------------------------------------------------------

export { splitSyllablePieces, splitWordIntoSyllables };
