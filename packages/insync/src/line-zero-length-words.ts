import type { LyricLine } from "./line";
import { drawnSyllables } from "./line-drawn-track";
import { type SyncGapTrack, timedWordSlotRanges } from "./line-sync-progress";
import { backgroundText, lineText } from "./line-text";
import { mainTrack, timedSyllables } from "./line-track";
import type { WordTiming } from "./word-timing";

// -- Types ---------------------------------------------------------------------

interface ZeroLengthWordIssue {
	lineId: string;
	lineIndex: number;
	track: SyncGapTrack;
	kind: "zero-length";
	count: number;
	problemSlots: readonly number[];
}

// -- Functions -----------------------------------------------------------------

// TTML writes whole milliseconds, so compare at that precision.
function hasNoLengthInFile(timed: WordTiming): boolean {
	return Math.round(timed.end * 1000) <= Math.round(timed.begin * 1000);
}

function trackIssue(
	line: LyricLine,
	lineIndex: number,
	track: SyncGapTrack,
	splitChar: string,
): ZeroLengthWordIssue | null {
	const words = track === "main" ? timedSyllables(mainTrack(line)) : drawnSyllables(line, "bg", splitChar);
	const zeroLength: number[] = [];
	words.forEach((word, index) => {
		if (hasNoLengthInFile(word)) zeroLength.push(index);
	});
	if (zeroLength.length === 0) return null;
	const text = track === "main" ? lineText(line, splitChar) : (backgroundText(line, splitChar) ?? "");
	const ranges = timedWordSlotRanges(text, words, splitChar);
	const problemSlots = zeroLength.flatMap((wordIndex) => {
		const range = ranges[wordIndex];
		return range ? Array.from({ length: range.end - range.start }, (_, offset) => range.start + offset) : [];
	});
	return { lineId: line.id, lineIndex, track, kind: "zero-length", count: zeroLength.length, problemSlots };
}

function zeroLengthWordIssues(lines: readonly LyricLine[], splitChar: string): ZeroLengthWordIssue[] {
	const issues: ZeroLengthWordIssue[] = [];
	lines.forEach((line, lineIndex) => {
		const main = trackIssue(line, lineIndex, "main", splitChar);
		const background = trackIssue(line, lineIndex, "background", splitChar);
		if (main) issues.push(main);
		if (background) issues.push(background);
	});
	return issues;
}

// -- Exports -------------------------------------------------------------------

export type { ZeroLengthWordIssue };
export { zeroLengthWordIssues };
