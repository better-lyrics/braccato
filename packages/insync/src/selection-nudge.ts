import type { TimeRange } from "./group-shared-timing";
import type { LineUpdate, LyricLine } from "./line";
import { applyLineUpdates } from "./line-apply-line-updates";
import { drawnSyllables } from "./line-drawn-track";
import { mainWordsEdit, manualBackgroundWordEdit } from "./line-lane-word-edits";
import { isSpanTimed, mainTrack, trackRole } from "./line-track";
import { withMainTrack, withTrackSpan } from "./line-track-writes";
import { lineLookup } from "./selection-resolve";
import { type StretchSelectionRef as NudgeSelection, selectedTracks } from "./selection-stretch-targets";
import type { Bounds } from "./word-bounds";

// -- Types --------------------------------------------------------------------

interface NudgeResult {
	appliedDelta: number;
	updates: LineUpdate[];
}

interface PartitionedSelections {
	wordSynced: NudgeSelection[];
	lineSynced: NudgeSelection[];
}

// -- Functions ----------------------------------------------------------------

function partitionNudgeSelections(
	rawLines: LyricLine[],
	selections: ReadonlyArray<NudgeSelection>,
	splitChar: string,
): PartitionedSelections {
	const wordSynced: NudgeSelection[] = [];
	const lineSynced: NudgeSelection[] = [];
	selectedTracks(rawLines, selections, splitChar, (selection) => lineSynced.push(selection), wordSynced);
	return { wordSynced, lineSynced };
}

// Clamp the whole selection together so mixed line and word timings keep their relative positions.
function shiftSelectionsTogether(
	rawLines: LyricLine[],
	partitioned: PartitionedSelections,
	requestedDelta: number,
	rangeOf: (line: LyricLine) => TimeRange,
	splitChar: string,
): NudgeResult {
	const { wordSynced, lineSynced } = partitioned;
	if (!lineSynced.length) return nudgeSelectedWords(rawLines, wordSynced, requestedDelta, rangeOf, splitChar);
	const lineProbe = shiftLineSyncedRows(rawLines, lineSynced, requestedDelta, rangeOf);
	if (!wordSynced.length || lineProbe.appliedDelta === 0) return lineProbe;
	const wordFinal = nudgeSelectedWords(rawLines, wordSynced, lineProbe.appliedDelta, rangeOf, splitChar);
	const unifiedDelta = wordFinal.appliedDelta;
	if (unifiedDelta === 0) return wordFinal;
	// A background edit can share a row with a line-synced main. Apply its main span last.
	// Recheck only the selected rows unless collecting them would copy the whole song.
	const selectedLine = lineLookup(rawLines, lineSynced.length);
	const rows =
		lineSynced.length < rawLines.length
			? lineSynced.map(({ lineId }) => selectedLine(lineId)).filter((line) => line !== undefined)
			: rawLines;
	const withWords = applyLineUpdates(rows, wordFinal.updates);
	const lineFinal = shiftLineSyncedRows(withWords, lineSynced, unifiedDelta, rangeOf);
	const shiftedLineIds = new Set(lineFinal.updates.map((update) => update.id));
	const wordOnly = wordFinal.updates.filter((update) => !shiftedLineIds.has(update.id));
	return { appliedDelta: unifiedDelta, updates: [...wordOnly, ...lineFinal.updates] };
}

function shiftLineSyncedRows(
	rawLines: LyricLine[],
	selections: ReadonlyArray<NudgeSelection>,
	requestedDelta: number,
	rangeOf: (line: LyricLine) => TimeRange,
): NudgeResult {
	if (selections.length === 0 || requestedDelta === 0) {
		return { appliedDelta: 0, updates: [] };
	}
	const direction = requestedDelta < 0 ? -1 : 1;
	let allowedMagnitude = Math.abs(requestedDelta);
	const selectedLine = lineLookup(rawLines, selections.length);
	const targets: { line: LyricLine; span: Bounds }[] = [];
	for (const sel of selections) {
		const line = selectedLine(sel.lineId);
		const main = line && mainTrack(line);
		if (!line || !main || !isSpanTimed(main)) continue;
		targets.push({ line, span: main });
		const range = rangeOf(line);
		const headroom = direction < 0 ? main.begin - range.min : range.max - main.end;
		if (headroom < allowedMagnitude) allowedMagnitude = headroom;
		if (allowedMagnitude <= 0) return { appliedDelta: 0, updates: [] };
	}
	if (targets.length === 0) return { appliedDelta: 0, updates: [] };
	const appliedDelta = direction * allowedMagnitude;
	const updates: LineUpdate[] = targets.map(({ line, span }) => ({
		id: line.id,
		updates: {
			tracks: withMainTrack(line, withTrackSpan(mainTrack(line), span.begin + appliedDelta, span.end + appliedDelta))
				.tracks,
		},
	}));
	return { appliedDelta, updates };
}

function nudgeSelectedWords(
	lines: LyricLine[],
	selections: ReadonlyArray<NudgeSelection>,
	requestedDelta: number,
	rangeOf: (line: LyricLine) => TimeRange,
	splitChar: string,
): NudgeResult {
	if (selections.length === 0 || requestedDelta === 0) {
		return { appliedDelta: 0, updates: [] };
	}

	const groups = selectedTracks(lines, selections, splitChar);
	if (groups.size === 0) return { appliedDelta: 0, updates: [] };

	const direction = requestedDelta < 0 ? -1 : 1;
	let allowedMagnitude = Math.abs(requestedDelta);

	for (const group of groups.values()) {
		const wordsArray = drawnSyllables(group.line, trackRole(group.type), splitChar);
		const range = rangeOf(group.line);
		// Walk from the edge we are moving toward, remembering the nearest unselected neighbour.
		let limit = direction < 0 ? range.min : range.max;
		for (let i = direction < 0 ? 0 : wordsArray.length - 1; i >= 0 && i < wordsArray.length; i -= direction) {
			const word = wordsArray[i];
			if (!group.indices.has(i)) {
				limit = direction < 0 ? word.end : word.begin;
				continue;
			}
			const headroom = direction < 0 ? word.begin - limit : limit - word.end;
			if (headroom < allowedMagnitude) allowedMagnitude = headroom;
			if (allowedMagnitude <= 0) return { appliedDelta: 0, updates: [] };
		}
	}

	const appliedDelta = direction * allowedMagnitude;
	const editsByLine = new Map<string, LineUpdate>();
	for (const { line, type, indices } of groups.values()) {
		const updatedWords = drawnSyllables(line, trackRole(type), splitChar).slice();
		for (const i of indices) {
			const word = updatedWords[i];
			updatedWords[i] = { ...word, begin: word.begin + appliedDelta, end: word.end + appliedDelta };
		}
		const previous = editsByLine.get(line.id)?.updates;
		const updates =
			type === "word"
				? mainWordsEdit(line, updatedWords, previous)
				: manualBackgroundWordEdit(line, updatedWords, splitChar, previous);
		editsByLine.set(line.id, { id: line.id, updates });
	}

	return { appliedDelta, updates: [...editsByLine.values()] };
}

// -- Exports ------------------------------------------------------------------

export { nudgeSelectedWords, partitionNudgeSelections, shiftLineSyncedRows, shiftSelectionsTogether };
