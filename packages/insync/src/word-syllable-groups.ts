import type { WordTiming } from "./word-timing";

// -- Types --------------------------------------------------------------------

interface SyllableGroup {
	startIndex: number;
	endIndex: number;
	originalWord: string;
}

type SyllablePosition = "none" | "first" | "middle" | "last";

// -- Functions ----------------------------------------------------------------

function joinsNextAt(words: readonly WordTiming[], index: number): boolean {
	return index < words.length - 1 && words[index].joinsNext;
}

function isInSyllableGroup(words: readonly WordTiming[], index: number): boolean {
	return joinsNextAt(words, index) || (index > 0 && joinsNextAt(words, index - 1));
}

function computeSyllableGroups(words: readonly WordTiming[]): SyllableGroup[] {
	const groups: SyllableGroup[] = [];
	let start = 0;
	for (let index = 0; index < words.length; index++) {
		if (joinsNextAt(words, index)) continue;
		if (index > start) {
			let originalWord = "";
			for (let i = start; i <= index; i++) {
				if (i in words) originalWord += words[i].text.trim();
			}
			groups.push({ startIndex: start, endIndex: index, originalWord });
		}
		start = index + 1;
	}
	return groups;
}

function getSyllablePositions(words: WordTiming[]): SyllablePosition[] {
	const positions = new Array<SyllablePosition>(words.length);
	let joined = false;
	for (let index = 0; index < words.length; index++) {
		const next = joinsNextAt(words, index);
		if (next) positions[index] = joined ? "middle" : "first";
		else positions[index] = joined ? "last" : "none";
		joined = next;
	}
	return positions;
}

function expandSelectionToGroupmates(words: WordTiming[], indices: number[]): number[] {
	const expanded = new Set<number>();
	for (const index of indices) if (index >= 0 && index < words.length) expanded.add(index);
	// Set iteration visits each newly added neighbor once, following joins in both directions.
	for (const index of expanded) {
		// A fractional position belongs to a group only when the syllables on either side are joined.
		const previous = Math.ceil(index) - 1;
		const next = Math.floor(index) + 1;
		if (previous >= 0 && joinsNextAt(words, previous)) expanded.add(previous);
		if (joinsNextAt(words, next - 1)) expanded.add(next);
	}
	return [...expanded].sort((a, b) => a - b);
}

// The left survivor takes the timing up to the first word boundary in a deletion. The right survivor
// takes the timing after the last boundary, or the whole joined run when there is no left groupmate.
function absorbDeletedSyllablesIntoNeighbors(words: WordTiming[], deletedIndices: Iterable<number>): WordTiming[] {
	const deleted = new Set(deletedIndices);
	if (!deleted.size) return words;

	let result = words;
	for (let first = 0; first < words.length; first++) {
		if (!deleted.has(first)) continue;
		const left = result[first - 1];
		let boundary: WordTiming | undefined;
		let end: number | undefined;
		let begin: number | undefined;
		let right = first;
		while (right < words.length && deleted.has(right)) {
			const word = words[right++];
			if (left?.joinsNext && !boundary) end = Math.max(end ?? word.end, word.end);
			if (!word.joinsNext) {
				boundary = word;
				begin = undefined;
			} else if (!left?.joinsNext || boundary) {
				begin = Math.min(begin ?? word.begin, word.begin);
			}
		}

		if (end !== undefined) {
			if (result === words) result = words.slice();
			const survivor = { ...left, end: end > left.end ? end : left.end };
			// Deleting spans never joins the words on either side: hand the last boundary back to the survivor.
			if (boundary && right < words.length) {
				if (!survivor.sep.endsWith(" ")) survivor.sep += boundary.sep;
				survivor.joinsNext = false;
			}
			result[first - 1] = survivor;
		}
		if (begin !== undefined && right < words.length) {
			if (result === words) result = words.slice();
			const survivor = words[right];
			result[right] = { ...survivor, begin: begin < survivor.begin ? begin : survivor.begin };
		}
		first = right;
	}
	return result;
}

// A word that stops joining gets a space after it, or syllablesText would glue it to the next word.
function endedWord(word: WordTiming): WordTiming {
	return { ...word, joinsNext: false, sep: word.sep.endsWith(" ") ? word.sep : `${word.sep} ` };
}

// A copy of a syllable whose next groupmate stays behind ends its word, so a paste never glues it to a stranger.
function copiedSyllable(words: readonly WordTiming[], index: number, copied: ReadonlySet<number>): WordTiming {
	const word = words[index];
	if (!word.joinsNext || (joinsNextAt(words, index) && copied.has(index + 1))) return { ...word };
	return endedWord(word);
}

function hasIntraGroupGap(words: WordTiming[]): boolean {
	for (let i = 0; i < words.length - 1; i++) {
		if (words[i].joinsNext && words[i].end < words[i + 1].begin) return true;
	}
	return false;
}

function closeIntraGroupGaps(words: WordTiming[]): WordTiming[] {
	let result = words;
	for (let i = 0; i < words.length - 1; i++) {
		if (words[i].joinsNext && words[i].end < words[i + 1].begin) {
			if (result === words) result = words.slice();
			result[i] = { ...words[i], end: words[i + 1].begin };
		}
	}
	return result;
}

// -- Exports ------------------------------------------------------------------

export type { SyllablePosition };
export {
	absorbDeletedSyllablesIntoNeighbors,
	closeIntraGroupGaps,
	computeSyllableGroups,
	copiedSyllable,
	endedWord,
	expandSelectionToGroupmates,
	getSyllablePositions,
	hasIntraGroupGap,
	isInSyllableGroup,
};
