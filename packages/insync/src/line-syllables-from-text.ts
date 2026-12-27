import type { LineTrack, Syllable, UntimedSyllable } from "./line";
import { timedSyllables, untimedSyllable } from "./line-track";
import { lcsPairs, wordKey } from "./word-alignment";
import { newWordId } from "./word-id";
import { remapWordTextsWithinLimit } from "./word-remap-text";
import { type TextPart, textParts } from "./word-text-parts";
import type { WordTiming } from "./word-timing";

// -- Tokens -------------------------------------------------------------------

// Text split the way Edit splits it, keeping each separator as typed.
function textSyllables(text: string, splitChar: string): UntimedSyllable[] {
	return untimedKeepingIds(textParts(text, splitChar), [], splitChar);
}

// -- Matching -----------------------------------------------------------------

function untimedKeepingIds(
	parts: TextPart[],
	old: readonly Syllable[],
	splitChar: string,
	from = 0,
): UntimedSyllable[] {
	const ids: string[] = [];
	if (old.length) {
		const key = (part: TextPart) => wordKey(part.text, splitChar);
		for (const [before, after] of lcsPairs(old.map(key), parts.map(key))) ids[after] = old[before].id;
	}
	const tail = from ? parts.slice(from) : parts;
	return tail.map((part, i) => ({ id: ids[from + i] ?? newWordId(), ...part }));
}

// A word placed after every timed word, with no time of its own, is what the timed words never reached.
function timedLength(remapped: readonly WordTiming[], timed: readonly WordTiming[]): number {
	let length = remapped.length;
	let timedIds: Set<string> | undefined;
	while (length > 0) {
		const word = remapped[length - 1];
		if (word.end > word.begin) break;
		timedIds ??= new Set(timed.map((syllable) => syllable.id));
		if (timedIds.has(word.id)) break;
		length--;
	}
	return length;
}

// -- Functions ----------------------------------------------------------------

// The timed syllables take the typed text the way timed words always have; the parts they never reach stay an untimed
// tail, keeping the ids of the untimed syllables they match.
function syllablesFromText(
	text: string,
	track: LineTrack | undefined,
	splitChar: string,
	limit = Number.POSITIVE_INFINITY,
): Syllable[] {
	const old = track?.syllables ?? [];
	const timed = timedSyllables(track);
	if (timed.length === 0) return untimedKeepingIds(textParts(text, splitChar), old, splitChar);
	const { words: remapped, untimedFrom } = remapWordTextsWithinLimit(timed, text, splitChar, limit);
	const length = untimedFrom < remapped.length ? untimedFrom : timedLength(remapped, timed);
	if (length === remapped.length) return remapped;
	const next = untimedFrom < remapped.length ? undefined : textParts(text, splitChar);
	const tail =
		next?.length === remapped.length
			? untimedKeepingIds(next, old, splitChar, length)
			: remapped.slice(length).map(untimedSyllable);
	return [...remapped.slice(0, length), ...tail];
}

// -- Exports ------------------------------------------------------------------

export { syllablesFromText, textSyllables };
