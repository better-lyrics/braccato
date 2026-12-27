import { withFreeIds } from "./word-id";
import { trimTrailingSpaceFromLast } from "./word-spaces";
import { endedWord } from "./word-syllable-groups";
import type { WordTiming } from "./word-timing";

// -- Types --------------------------------------------------------------------

interface WordUnit {
	words: WordTiming[];
	first: number;
	last: number;
}

interface MergeOptions {
	// The caller re-times the result into order.
	keepWordsWhole?: boolean;
}

// -- Functions ----------------------------------------------------------------

// Merges incoming words into an existing word track in time order. Incoming words keep their own
// internal structure, and every seam between existing and incoming content, or any join whose
// syllable no longer follows it, becomes a word boundary.
// `untimed` are the track's untimed syllables, whose ids incoming words must not take either.
function mergeWordsIntoTrack(
	existing: WordTiming[],
	incoming: WordTiming[],
	untimed: readonly { id: string }[] = [],
	{ keepWordsWhole = false }: MergeOptions = {},
): WordTiming[] {
	if (incoming.length === 0) return existing;

	const freshIncoming = withFreeIds(incoming, untimed.length ? [...existing, ...untimed] : existing);
	const successor = new Map<WordTiming, WordTiming>();
	const units: WordUnit[] = [];

	// In time order, each gap starts its search where the last one stopped. Accept unordered imports too.
	let cursor = 0;
	let ordered: boolean | undefined;
	function beginsInGap(before: WordTiming, after: WordTiming) {
		if (!(before.end < after.begin)) return false;
		ordered ??= existing.every((word, i) => i === 0 || existing[i - 1].begin <= word.begin);
		if (!ordered) return existing.some((word) => word.begin >= before.end && word.begin < after.begin);
		while (cursor > 0 && existing[cursor - 1].begin >= before.end) cursor--;
		while (cursor < existing.length && existing[cursor].begin < before.end) cursor++;
		return cursor < existing.length && existing[cursor].begin < after.begin;
	}

	// A joined group moves as one unit so overlapping syllables stay together, but it breaks where
	// an existing word begins in a gap between two incoming syllables, so the track stays in time order.
	function addUnits(words: WordTiming[]) {
		let first = 0;
		for (let i = 0; i < words.length; i++) {
			const word = words[i];
			const next = words[i + 1];
			if (word.joinsNext) {
				successor.set(word, next);
				if (next && (keepWordsWhole || (words === freshIncoming && !beginsInGap(word, next)))) continue;
			}
			units.push({ words, first, last: i });
			first = i + 1;
		}
	}

	addUnits(existing);
	addUnits(freshIncoming);
	units.sort((a, b) => a.words[a.first].begin - b.words[b.first].begin);

	const spaced: WordTiming[] = [];
	let source: WordTiming[] | undefined;
	for (const { words, first, last } of units) {
		for (let i = first; i <= last; i++) {
			const previous = spaced[spaced.length - 1];
			if (previous && (source !== words || (previous.joinsNext && successor.get(previous) !== words[i]))) {
				spaced[spaced.length - 1] = endedWord(previous);
			}
			spaced.push(words[i]);
			source = words;
		}
	}
	return trimTrailingSpaceFromLast(spaced);
}

// -- Exports ------------------------------------------------------------------

export { mergeWordsIntoTrack };
