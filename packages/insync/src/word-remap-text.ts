import { splitTrailingWhitespace } from "./from-words";
import { msFromSeconds } from "./time";
import { lcsPairs, wordKey } from "./word-alignment";
import type { Bounds } from "./word-bounds";
import { synthesizeBracketedWord } from "./word-clone";
import { textSlots } from "./word-letter-slots";
import { textParts } from "./word-text-parts";
import type { WordTiming } from "./word-timing";

// -- Helpers ------------------------------------------------------------------

function tokenizeWordTexts(text: string, splitChar: string): string[] {
	const parts = textParts(text, splitChar);
	return parts.map(({ text, sep }, i) => (sep && i < parts.length - 1 ? `${text} ` : text));
}

// A bracket typed straight after a word starts a part of its own, so the word keeps its timing and the bracket can
// become a background. A part a timed word already holds whole, bracket and all, stays one part. Returns the parts and
// the indices of the parts that run into the next with no space and no split mark.
function withTypedGroupsApart(
	texts: string[],
	oldKeys: readonly string[],
	splitChar: string,
): { texts: string[]; glued: ReadonlySet<number> } {
	const glued = new Set<number>();
	if (!texts.some((text) => text.indexOf("(", 1) > 0)) return { texts, glued };
	const existing = new Set(oldKeys);
	const parts: string[] = [];
	for (const text of texts) {
		const open = text.indexOf("(", 1);
		if (open < 1 || existing.has(wordKey(text, splitChar))) {
			parts.push(text);
			continue;
		}
		glued.add(parts.length);
		parts.push(text.slice(0, open), text.slice(open));
	}
	return { texts: parts, glued };
}

// A boundary the edit left alone keeps its join (a word can end without a space); elsewhere the typed
// text decides: a part runs into the next one unless a space ends it.
function typedWords(
	texts: readonly string[],
	oldWords: readonly WordTiming[],
	oldIndexOf: readonly (number | undefined)[],
	glued: ReadonlySet<number>,
): WordTiming[] {
	return texts.map((text, i) => {
		const old = oldIndexOf[i];
		const part = splitTrailingWhitespace(text);
		const joinsNext = i < texts.length - 1 && !text.endsWith(" ") && !glued.has(i);
		if (old === undefined) return synthesizeBracketedWord({ ...part, begin: 0, end: 0, joinsNext });
		const source = oldWords[old];
		const untouched = oldIndexOf[i + 1] === old + 1 && source.sep === part.sep;
		// A word end the text never shows, on a word the edit retyped, takes the split mark the typed text has there.
		const hidden = source.sep === "" && !source.joinsNext && source.text !== part.text;
		return { ...source, ...part, joinsNext: untouched && !hidden ? source.joinsNext : joinsNext };
	});
}

interface Delay {
	// The first word that moves later, the first shared word, and the first typed word of the run.
	from: number;
	start: number;
	run: number;
	ms: number;
}

interface LimitedWords {
	words: WordTiming[];
	// Words from here on are left untimed: the line had no room for them before its limit.
	untimedFrom: number;
}

// The fewest kept words next to a typed run whose time, with the run's slot, gives every word a millisecond: first the
// words after it, then the words before it. Slots by text index; a kept word an earlier run already shared with is read
// at its shared slot, so two runs never hand out the same time. Where all the kept words around it have no time to
// give, the last of them ends that many milliseconds later and every word after it moves with it, so no word is ever
// under a millisecond.
function shareSlots(
	texts: readonly string[],
	oldIndexOf: readonly (number | undefined)[],
	words: WordTiming[],
	slot: Bounds,
	runStart: number,
	runEnd: number,
): Delay | null {
	let from = runStart;
	let to = runEnd;
	let { begin, end } = slot;
	// Only divide up the text once, after finding the first span with room.
	let missing: number;
	for (;;) {
		missing = to - from - (msFromSeconds(end) - msFromSeconds(begin));
		if (missing <= 0 || Number.isNaN(missing)) break;
		if (oldIndexOf[to] !== undefined) end = words[to++].end;
		else if (oldIndexOf[from - 1] !== undefined) begin = words[--from].begin;
		else break;
	}
	if (missing > 0) end = atMs(end, missing);
	const slots = textSlots(texts.slice(from, to), begin, end) ?? [];
	for (let i = 0; i < slots.length; i++) {
		words[from + i].begin = slots[i].begin;
		words[from + i].end = slots[i].end;
	}
	return missing > 0 ? { from: to, start: from, run: runStart, ms: missing } : null;
}

const atMs = (seconds: number, ms: number) => Math.round((seconds + ms / 1000) * 1e9) / 1e9;

// -- Functions ----------------------------------------------------------------

function insertSlot(prevEnd: number, nextBegin: number): { begin: number; end: number } {
	return { begin: prevEnd, end: Math.max(prevEnd, nextBegin) };
}

// Words moved later for room stay before `limit`, where the line must end (the song's end, the next line's start): spread
// at a millisecond each from the first moved word when that fits, else the typed run and every word after it untimed.
function remapWordTextsWithinLimit(
	oldWords: WordTiming[],
	newText: string,
	splitChar: string,
	limit = Number.POSITIVE_INFINITY,
): LimitedWords {
	const oldKeys = oldWords.map((w) => wordKey(w.text, splitChar));
	const { texts, glued } = withTypedGroupsApart(tokenizeWordTexts(newText, splitChar), oldKeys, splitChar);
	if (!oldWords.length || !texts.length) return { words: typedWords(texts, oldWords, [], glued), untimedFrom: 0 };
	const newKeys = texts.map((value) => wordKey(value, splitChar));
	const sameCount = texts.length === oldWords.length;
	const pairs = sameCount && newKeys.every((key, i) => key === oldKeys[i]) ? [] : lcsPairs(oldKeys, newKeys);
	const oldIndexOf: Array<number | undefined> = new Array(texts.length);
	// Same count with every kept word in its place is a rename; a word that moved means words merged and others came.
	if (sameCount && pairs.every(([oldIdx, newIdx]) => oldIdx === newIdx)) {
		for (let i = 0; i < texts.length; i++) oldIndexOf[i] = i;
	} else {
		for (const [oldIdx, newIdx] of pairs) oldIndexOf[newIdx] = oldIdx;
	}

	// Every word here is a fresh copy. Shared slots can retime their neighbours directly.
	const words = typedWords(texts, oldWords, oldIndexOf, glued);
	const delays: Delay[] = [];
	let i = 0;
	while (i < texts.length) {
		if (oldIndexOf[i] !== undefined) {
			i++;
			continue;
		}
		let runEnd = i + 1;
		while (runEnd < texts.length && oldIndexOf[runEnd] === undefined) runEnd++;
		const prevOld = oldIndexOf[i - 1] ?? -1;
		const nextOld = oldIndexOf[runEnd] ?? oldWords.length;
		const rightBracket = oldWords[nextOld];

		let slot: Bounds;
		if (prevOld + 1 < nextOld) {
			slot = { begin: oldWords[prevOld + 1].begin, end: oldWords[nextOld - 1].end };
		} else {
			const prevEnd = oldWords[prevOld]?.end ?? rightBracket.begin;
			slot = insertSlot(prevEnd, rightBracket?.begin ?? prevEnd);
		}
		// With under a millisecond each, the typed words share the time of the kept words around them by letters, as a
		// typed split does; a run after every kept word stays for the untimed tail.
		const count = runEnd - i;
		const step = (slot.end - slot.begin) / count;
		for (let k = 0; k < count; k++) {
			words[i + k].begin = slot.begin + step * k;
			words[i + k].end = slot.begin + step * (k + 1);
		}
		if (rightBracket && msFromSeconds(slot.end) - msFromSeconds(slot.begin) < count) {
			const delay = shareSlots(texts, oldIndexOf, words, slot, i, runEnd);
			if (delay) delays.push(delay);
		}
		i = runEnd;
	}
	return withinLimit(words, delays, limit);
}

// Words moved by more than one run settle in order: none starts before the one ahead of it ends, none is under a
// millisecond, and a word left for the untimed tail sits where the timed ones end.
function settle(words: WordTiming[], delays: readonly Delay[]): void {
	let endMs = Number.NEGATIVE_INFINITY;
	let delayMs = 0;
	let nextDelay = 0;
	for (let i = 0; i < words.length; i++) {
		// Each delay starts no later than the next typed run.
		while (delays[nextDelay]?.from === i) delayMs += delays[nextDelay++].ms;
		const word = words[i];
		if (delayMs > 0) {
			word.begin = atMs(word.begin, delayMs);
			word.end = atMs(word.end, delayMs);
		}
		const beginMs = Math.max(msFromSeconds(word.begin), endMs);
		const isTail = word.end <= word.begin;
		const nextEndMs = isTail ? beginMs : Math.max(msFromSeconds(word.end), beginMs + 1);
		if (!isTail) endMs = nextEndMs;
		if (beginMs === msFromSeconds(word.begin) && nextEndMs === msFromSeconds(word.end)) continue;
		word.begin = beginMs / 1000;
		word.end = nextEndMs / 1000;
	}
}

// Words from `from` on, spread at a millisecond or more each over what is left before the limit; null when they do
// not fit or there are none.
function spreadToLimit(words: readonly WordTiming[], from: number, limit: number): WordTiming[] | null {
	let count = words.length - from;
	while (count > 0 && words[from + count - 1].end <= words[from + count - 1].begin) count--;
	if (count <= 0) return null;
	const fromMs = msFromSeconds(words[from].begin);
	const limitMs = msFromSeconds(limit);
	if (from > 0 && msFromSeconds(words[from - 1].end) > fromMs) return null;
	const roomMs = limitMs - fromMs;
	if (roomMs < count) return null;
	const at = (k: number) => (fromMs + Math.floor((k * roomMs) / count)) / 1000;
	return words.map((word, index) => {
		const k = index - from;
		if (k < 0) return word;
		if (k >= count) return { ...word, begin: limitMs / 1000, end: limitMs / 1000 };
		return { ...word, begin: at(k), end: at(k + 1) };
	});
}

function withinLimit(words: WordTiming[], delays: readonly Delay[], limit: number): LimitedWords {
	if (delays.length === 0) return { words, untimedFrom: words.length };
	settle(words, delays);
	const limitMs = msFromSeconds(limit);
	if (words.every((word) => msFromSeconds(word.end) <= limitMs)) return { words, untimedFrom: words.length };
	// A shared slot cannot cross another typed run, so the first delay has the earliest bounds.
	const { from, start, run } = delays[0];
	const spread = (from < words.length && spreadToLimit(words, from, limit)) || spreadToLimit(words, start, limit);
	if (spread) return { words: spread, untimedFrom: spread.length };
	const pastLimit = words.findIndex((word) => msFromSeconds(word.end) > limitMs);
	return { words, untimedFrom: Math.min(pastLimit, run) };
}

function remapWordTextsPreservingTiming(oldWords: WordTiming[], newText: string, splitChar: string): WordTiming[] {
	return remapWordTextsWithinLimit(oldWords, newText, splitChar).words;
}

// -- Exports ------------------------------------------------------------------

export { insertSlot, remapWordTextsPreservingTiming, remapWordTextsWithinLimit };
