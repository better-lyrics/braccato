import { newWordId } from "./word-id";
import { type TextPart, textParts } from "./word-text-parts";
import type { WordTiming } from "./word-timing";

// -- Constants ----------------------------------------------------------------

const DEFAULT_BG_WORD_DURATION = 0.3;
// Seeded words get a millisecond each or are not seeded, so a span too short for them never holds zero-length words.
const SHORTEST_SEEDED_WORD = 0.001;

// -- Functions ----------------------------------------------------------------

function splitIntoWords(text: string, splitChar: string): string[] {
	if (!text.includes(splitChar)) return text.match(/\S+/g) ?? [];
	return textParts(text, splitChar).map((part) => part.text);
}

function splitIntoWordsWithMeta(text: string, splitChar: string): { parts: string[]; trailingSpace: boolean[] } {
	const parts = textParts(text, splitChar);
	return {
		parts: parts.map((part) => part.text),
		trailingSpace: parts.map((part, index) => part.sep !== "" && index < parts.length - 1),
	};
}

// Seeded words keep split joins, with one space between tokens and no trailing separator.
function timedWord(parts: readonly TextPart[], index: number, begin: number, end: number): WordTiming {
	const { text, sep, joinsNext } = parts[index];
	const space = sep !== "" && index < parts.length - 1;
	return { text, begin, end, id: newWordId(), sep: space ? " " : "", joinsNext };
}

// Evenly timed parts of a text, as a line-synced line's span becomes words.
function evenlyTimedWords(text: string, begin: number, end: number, splitChar: string): WordTiming[] {
	const parts = textParts(text, splitChar);
	const wordDuration = (end - begin) / parts.length;
	return parts.map((_, i) => timedWord(parts, i, begin + i * wordDuration, begin + (i + 1) * wordDuration));
}

// -- Word Distribution --------------------------------------------------------

function distributeParts(parts: readonly TextPart[], begin: number, end: number): WordTiming[] {
	if (parts.length === 0) return [];
	const totalChars = parts.reduce((sum, part) => sum + part.text.length, 0);
	const duration = end - begin;
	let currentTime = begin;
	return parts.map((part, index) => {
		const start = currentTime;
		const wordDuration = (part.text.length / totalChars) * duration;
		currentTime += wordDuration;
		return timedWord(parts, index, start, currentTime);
	});
}

function distributeWordsInLine(text: string, begin: number, end: number, splitChar: string): WordTiming[] {
	return distributeParts(textParts(text, splitChar), begin, end);
}

// -- BG Word Creation ---------------------------------------------------------

function createInitialBgWords(
	backgroundText: string,
	begin: number,
	end: number | undefined,
	splitChar: string,
	songEnd = Number.POSITIVE_INFINITY,
): WordTiming[] {
	const parts = textParts(backgroundText, splitChar);
	const wordCount = parts.length;
	if (wordCount === 0) return [];
	const resolvedEnd = Math.min(end ?? begin + wordCount * DEFAULT_BG_WORD_DURATION, songEnd);
	if (resolvedEnd - begin < wordCount * SHORTEST_SEEDED_WORD) return [];
	return distributeParts(parts, begin, resolvedEnd);
}

// A span for a background that must be timed: it ends by the song's end and starts early enough to last a millisecond.
function spanWithRoom(
	begin: number,
	end: number,
	songEnd = Number.POSITIVE_INFINITY,
): { begin: number; end: number } | null {
	const last = Math.min(end, songEnd);
	const first = Math.max(0, Math.min(begin, last - SHORTEST_SEEDED_WORD));
	return last > first ? { begin: first, end: last } : null;
}

// The span a line-synced line's background is seeded over, the one the seeded words would cover.
function createInitialBgSpan(
	backgroundText: string,
	begin: number,
	end: number | undefined,
	splitChar: string,
	songEnd = Number.POSITIVE_INFINITY,
): { begin: number; end: number } | null {
	const wordCount = textParts(backgroundText, splitChar).length;
	if (wordCount === 0) return null;
	return spanWithRoom(begin, end ?? begin + wordCount * DEFAULT_BG_WORD_DURATION, songEnd);
}

// -- Exports ------------------------------------------------------------------

export {
	createInitialBgSpan,
	createInitialBgWords,
	DEFAULT_BG_WORD_DURATION,
	distributeWordsInLine,
	evenlyTimedWords,
	splitIntoWords,
	spanWithRoom,
	splitIntoWordsWithMeta,
};
