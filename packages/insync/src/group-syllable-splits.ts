import { splitWordsKeepingTransliteration } from "./language-reconcile-syllable-split";
import type { LineTrack, LyricLine } from "./line";
import { syllablesFromText } from "./line-syllables-from-text";
import { backgroundText, lineText } from "./line-text";
import { type WordTrack, mainTrack, trackRole, trackWords, untimedSyllable, untimedSyllablesOf } from "./line-track";
import { withRoleTrack, withTrackSyllables, withTrackText } from "./line-track-writes";
import { splitWordIntoSyllables } from "./single-word-syllable-split";
import { withoutSplitCharacter } from "./split-character-text";
import type { WordTiming } from "./word-timing";

// -- Types --------------------------------------------------------------------

interface TrackSplits {
	text: string;
	plain: string;
	words?: WordTiming[];
	textSplits: Set<number>;
	wordSplits: Set<number>;
}

interface TrackPlan {
	type: WordTrack;
	copies: TrackSplits[];
	targets: number[];
}

// -- Helpers ------------------------------------------------------------------

function textOf(line: LyricLine, type: WordTrack, splitChar: string): string {
	return type === "word" ? lineText(line, splitChar) : (backgroundText(line, splitChar) ?? "");
}

// The timed words keep their own text; the text gives the joint after them and the untimed syllables that follow.
function textedSyllables(track: LineTrack, text: string, words: readonly WordTiming[], splitChar: string) {
	const parts = syllablesFromText(text, { ...track, syllables: track.syllables.map(untimedSyllable) }, splitChar);
	const last = words.length - 1;
	const closing = {
		...words[last],
		sep: parts[last]?.sep ?? words[last].sep,
		joinsNext: parts[last]?.joinsNext ?? false,
	};
	return [...words.with(last, closing), ...parts.slice(words.length)];
}

function isSpace(char: string | undefined): boolean {
	return char !== undefined && char.trim() === "";
}

// Offsets into the split-free text where a split character divides two letters.
function textSplitOffsets(text: string, plain: string, splitChar: string): Set<number> {
	const offsets = new Set<number>();
	let at = 0;
	for (const piece of text.split(splitChar).slice(0, -1)) {
		at += piece.length;
		if (at > 0 && !isSpace(plain[at - 1]) && !isSpace(plain[at]) && at < plain.length) offsets.add(at);
	}
	return offsets;
}

// Null when the timed words do not spell the start of the text word by word.
function wordSplitOffsets(words: readonly WordTiming[], plain: string): Set<number> | null {
	const offsets = new Set<number>();
	let at = plain.length - plain.trimStart().length;
	for (const word of words) {
		const spaced = word.text + word.sep;
		if (word.text === "" || word.text.trim() !== word.text || !plain.startsWith(spaced, at)) return null;
		at += spaced.length;
		if (!isSpace(plain[at - 1]) && at < plain.length) offsets.add(at);
	}
	return offsets;
}

// Per word, one copy's splits must contain every other copy's. At each split keep just the copies
// that have every split so far in this word. If none remain the splits cross.
function planTrack(lines: readonly LyricLine[], type: WordTrack, splitChar: string): TrackPlan | null {
	const copies: TrackSplits[] = [];
	const targets: number[] = [];
	const plan = { type, copies, targets };
	for (const line of lines) {
		const text = textOf(line, type, splitChar);
		const plain = withoutSplitCharacter(text, splitChar);
		const words = trackWords(line, type);
		const wordSplits = words ? wordSplitOffsets(words, plain) : new Set<number>();
		if (!wordSplits) return null;
		const textSplits = textSplitOffsets(text, plain, splitChar);
		copies.push({ text, plain, words, textSplits, wordSplits });
	}
	if (!copies.some((copy) => copy.textSplits.size || copy.wordSplits.size)) return plan;

	const plain = copies[0].plain;
	let candidates = copies;
	for (let offset = 1; offset < plain.length; offset++) {
		if (isSpace(plain[offset]) || isSpace(plain[offset - 1])) {
			candidates = copies;
			continue;
		}
		const hasSplit = (copy: TrackSplits) => copy.textSplits.has(offset) || copy.wordSplits.has(offset);
		if (!copies.some(hasSplit)) continue;
		candidates = candidates.filter(hasSplit);
		if (!candidates.length) return null;
		targets.push(offset);
	}
	return plan;
}

function withSplitsAdded(text: string, offsets: ReadonlySet<number>, splitChar: string): string {
	let result = "";
	let plainAt = 0;
	for (let i = 0; i < text.length; ) {
		if (text.startsWith(splitChar, i)) {
			result += splitChar;
			i += splitChar.length;
			continue;
		}
		if (offsets.has(plainAt)) result += splitChar;
		result += text[i];
		plainAt++;
		i++;
	}
	return result;
}

function wordSplitPoints(words: readonly WordTiming[], plain: string, points: readonly number[]): number[][] {
	// Targets are collected in text order, so each split belongs to at most one timed word.
	let next = 0;
	let at = plain.length - plain.trimStart().length;
	return words.map((word) => {
		const start = at;
		at += word.text.length + word.sep.length;
		const contentEnd = start + word.text.length;
		const inside: number[] = [];
		while (next < points.length && points[next] < contentEnd) {
			const offset = points[next++];
			if (offset > start) inside.push(offset - start);
		}
		return inside;
	});
}

function evenedTrack(line: LyricLine, plan: TrackPlan, copyIndex: number, splitChar: string): LyricLine {
	const { type, targets } = plan;
	const { text, plain, words, textSplits, wordSplits } = plan.copies[copyIndex];
	if (!targets.length || !text) return line;
	const addedToText = new Set<number>();
	const addedToWords: number[] = [];
	for (const offset of targets) {
		if (!textSplits.has(offset)) addedToText.add(offset);
		if (words && !wordSplits.has(offset)) addedToWords.push(offset);
	}
	if (!addedToText.size && !addedToWords.length) return line;
	const target = addedToText.size ? withSplitsAdded(text, addedToText, splitChar) : text;
	const role = trackRole(type);
	let current = line;
	if (words && addedToWords.length) {
		const points = wordSplitPoints(words, plain, addedToWords);
		// The timed words lead the track; the untimed syllables after them stay as they are.
		const tail = untimedSyllablesOf(line, role);
		for (let index = words.length - 1; index >= 0; index--) {
			if (points[index].length === 0) continue;
			const syllables = splitWordIntoSyllables({ word: words[index], splitPoints: points[index] });
			const split = splitWordsKeepingTransliteration(current, type, index, syllables, splitChar);
			const written = split?.words ?? (trackWords(current, type) ?? words).toSpliced(index, 1, ...syllables);
			current = withRoleTrack(current, role, (track) => withTrackSyllables(track, [...written, ...tail]));
			if (split) current = { ...current, languages: split.languages };
		}
	}
	const timed = trackWords(current, type);
	return withRoleTrack(current, role, (track) =>
		timed?.length
			? withTrackSyllables(track, textedSyllables(track, target, timed, splitChar))
			: withTrackText(track, target, splitChar),
	);
}

// -- Functions ----------------------------------------------------------------

function repeatKey(line: LyricLine, splitChar: string): string {
	return [
		mainTrack(line).agentId,
		withoutSplitCharacter(lineText(line, splitChar), splitChar),
		withoutSplitCharacter(backgroundText(line, splitChar) ?? "", splitChar),
	].join("\u0000");
}

// Null when the copies cannot share one split without changing their text or losing a timed boundary.
function withEvenSyllableSplits(
	lines: readonly LyricLine[],
	starts: readonly number[],
	length: number,
	splitChar: string,
): LyricLine[] | null {
	const result = [...lines];
	for (let offset = 0; offset < length; offset++) {
		const copies = starts.map((start) => lines[start + offset]);
		const key = repeatKey(copies[0], splitChar);
		if (copies.some((copy) => repeatKey(copy, splitChar) !== key)) return null;
		const main = planTrack(copies, "word", splitChar);
		if (!main) return null;
		const bg = planTrack(copies, "bg", splitChar);
		if (!bg) return null;
		for (const [index, start] of starts.entries()) {
			const copy = evenedTrack(copies[index], main, index, splitChar);
			result[start + offset] = evenedTrack(copy, bg, index, splitChar);
		}
	}
	return result;
}

// -- Exports ------------------------------------------------------------------

export { repeatKey, withEvenSyllableSplits };
