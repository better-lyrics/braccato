import { getLinkScope, unlinkLines } from "./group-linking";
import { lineInstanceKey } from "./instance-key";
import type { LyricLine } from "./line";
import { withManualBackgroundWords, withSeededBackground } from "./line-background";
import { drawnSyllables } from "./line-drawn-track";
import { hasAnyTiming, isLineSynced } from "./line-predicates";
import { isSpanTimed, mainTrack, roleWords, timedSyllables, trackOf } from "./line-track";
import { withMainTrack, withTrackWords, withoutTrackTiming } from "./line-track-writes";
import { selectionIndexesByLine } from "./selection-indexes-by-line";
import { absorbDeletedSyllablesIntoNeighbors } from "./word-syllable-groups";
import type { WordTiming } from "./word-timing";

interface DeletionSelection {
	lineId: string;
	type: "word" | "bg";
	wordIndex: number;
}

interface DeletionIndexes {
	mainIdxs: Set<number>;
	bgIdxs: Set<number>;
}

type LinkedSlot = Partial<Record<keyof DeletionIndexes, Map<number, Set<number>>>>;

// -- Helpers ------------------------------------------------------------------

// The word left before deleted words takes the seam of the last of them only when that one ended a word, so the track reads as if they were never there.
function remainingWords(words: readonly WordTiming[], deleted: ReadonlySet<number>): WordTiming[] {
	const remaining: WordTiming[] = [];
	words.forEach((word, index) => {
		if (!deleted.has(index)) remaining.push(word);
		else if (remaining.length > 0 && (!word.joinsNext || remaining[remaining.length - 1].joinsNext))
			remaining[remaining.length - 1] = {
				...remaining[remaining.length - 1],
				sep: word.sep,
				joinsNext: word.joinsNext,
			};
	});
	return remaining;
}

function deleteFromLines(
	linesById: Map<string, LyricLine>,
	byLine: Map<string, DeletionIndexes>,
	updatedById: Map<string, LyricLine>,
	splitChar: string,
	songEnd: number,
): void {
	for (const [lineId, { mainIdxs, bgIdxs }] of byLine) {
		const line = linesById.get(lineId);
		if (!line) continue;

		const mainWords = mainIdxs.size > 0 && roleWords(line, "main");
		const main = mainTrack(line);
		let updatedLine = line;
		if (isLineSynced(line) && mainIdxs.has(0)) {
			updatedLine = withMainTrack(line, withoutTrackTiming(main));
		} else if (mainWords) {
			const nextMain = remainingWords(absorbDeletedSyllablesIntoNeighbors(mainWords, mainIdxs), mainIdxs);
			updatedLine = withMainTrack(
				line,
				nextMain.length > 0 ? withTrackWords(main, nextMain) : withoutTrackTiming(main),
			);
		}

		const bgWords = bgIdxs.size > 0 && drawnSyllables(line, "bg", splitChar);
		if (bgWords && bgWords.length > 0) {
			const remaining = remainingWords(absorbDeletedSyllablesIntoNeighbors(bgWords, bgIdxs), bgIdxs);
			updatedLine = withManualBackgroundWords(updatedLine, remaining, splitChar);
			// A line-synced line's background is always timed, so lyrics left with no timed word are seeded again.
			if (isLineSynced(updatedLine)) updatedLine = withSeededBackground(updatedLine, splitChar, songEnd);
		}

		updatedById.set(lineId, updatedLine);
	}
}

function emptiedInstanceKeys(lines: LyricLine[], updatedById: Map<string, LyricLine>): Set<string> {
	const emptied = new Set<string>();
	for (const updated of updatedById.values()) {
		const key = lineInstanceKey(updated);
		if (key && !hasAnyTiming(updated)) emptied.add(key);
	}

	for (const line of lines) {
		if (!emptied.size) break;
		const key = lineInstanceKey(line);
		if (key && emptied.has(key) && hasAnyTiming(updatedById.get(line.id) ?? line)) emptied.delete(key);
	}
	return emptied;
}

function slotKey(line: LyricLine, emptied: Set<string>) {
	const scope = getLinkScope(line);
	if (!scope || Number.isNaN(scope.templateLineIdx)) return null;
	if (emptied.size > 0 && emptied.has(lineInstanceKey(line) ?? "")) return null;
	return `${scope.groupId}:${scope.templateLineIdx}`;
}

function trackLength(line: LyricLine, field: keyof DeletionIndexes) {
	const track = trackOf(line, field === "mainIdxs" ? "main" : "bg");
	return track && isSpanTimed(track) ? 1 : timedSyllables(track).length;
}

// A partial delete reaches linked copies at the same slot and track length. Emptying an instance stays local.
function linkedDeletes(
	lines: LyricLine[],
	linesById: Map<string, LyricLine>,
	byLine: Map<string, DeletionIndexes>,
	emptied: Set<string>,
): Map<string, DeletionIndexes> {
	const fields = ["mainIdxs", "bgIdxs"] as const;
	const slots = new Map<string, LinkedSlot>();
	for (const [id, selection] of byLine) {
		const line = linesById.get(id);
		if (!line) continue;
		const key = slotKey(line, emptied);
		if (!key) continue;
		let slot = slots.get(key);
		if (!slot) {
			slot = {};
			slots.set(key, slot);
		}
		for (const field of fields) {
			if (!selection[field].size) continue;
			slot[field] ??= new Map();
			const length = trackLength(line, field);
			const indices = slot[field].get(length);
			if (indices) {
				for (const index of selection[field]) indices.add(index);
			} else slot[field].set(length, new Set(selection[field]));
		}
	}

	const changed = new Map<string, DeletionIndexes>();
	if (!slots.size) return changed;
	for (const line of lines) {
		const key = slotKey(line, emptied);
		const slot = key && slots.get(key);
		if (!slot) continue;
		for (const field of fields) {
			const indices = slot[field]?.get(trackLength(line, field));
			if (!indices) continue;
			const selection = changed.get(line.id) ?? byLine.get(line.id) ?? { mainIdxs: new Set(), bgIdxs: new Set() };
			const before = selection[field].size;
			for (const index of indices) selection[field].add(index);
			if (selection[field].size > before) changed.set(line.id, selection);
		}
	}
	return changed;
}

// -- Deletion -----------------------------------------------------------------

function applyWordDeletion(
	lines: LyricLine[],
	selectedWords: ReadonlyArray<DeletionSelection>,
	splitChar: string,
	songEnd = Number.POSITIVE_INFINITY,
): LyricLine[] {
	if (selectedWords.length === 0) return lines;

	const linesById = new Map<string, LyricLine>();
	for (const line of lines) linesById.set(line.id, line);
	const byLine = selectionIndexesByLine(selectedWords);
	const updatedById = new Map<string, LyricLine>();
	deleteFromLines(linesById, byLine, updatedById, splitChar, songEnd);
	const emptied = emptiedInstanceKeys(lines, updatedById);
	const copies = linkedDeletes(lines, linesById, byLine, emptied);
	deleteFromLines(linesById, copies, updatedById, splitChar, songEnd);

	const result = lines.map((line) => updatedById.get(line.id) ?? line);
	if (emptied.size === 0) return result;

	// An emptied instance becomes standalone placeholder rows, so paste-as-instance can refill it without an orphan banner.
	return unlinkLines(result, (line) => emptied.has(lineInstanceKey(line) ?? ""));
}

export type { DeletionSelection };
export { applyWordDeletion };
