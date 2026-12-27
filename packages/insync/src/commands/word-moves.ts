import { type TimeRange, timeRangeResolver } from "../group-shared-timing";
import type { LanguagePiece, LanguageSide } from "../language";
import { pieceOf, withAddedPieces } from "../language-pieces";
import type { LineUpdate, LyricLine } from "../line";
import { drawnPieces, drawnSyllables } from "../line-drawn-track";
import { manualBackgroundWordEdit } from "../line-lane-word-edits";
import { type WordTrack, trackRole, untimedSyllablesOf } from "../line-track";
import { mainTimingEdit } from "../line-track-writes";
import { selectionIndexesByLine } from "../selection-indexes-by-line";
import type { SyllableAddress } from "../selection-model";
import { type ResolvedAddress, resolveAddresses, resolveLineIndex } from "../selection-resolve";
import { cloneWord } from "../word-clone";
import { newWordId } from "../word-id";
import { mergeWordsIntoTrack } from "../word-merge-track";
import { type WordMove, applyWordMoveAcrossLines } from "../word-move-across-lines";
import { boundsOverlap } from "../word-overlap";
import { withReorderDetaches } from "../word-reorder-detach";
import { reorderWordTrack } from "../word-reorder-track";
import type { WordTiming } from "../word-timing";
import type { LyricCommand } from "./command";
import { lineEditCommand } from "./line-edits";
import { type LyricRoot, refused } from "./outcome";

// -- Types --------------------------------------------------------------------

interface MoveArgs {
	addresses: readonly SyllableAddress[];
	timeDelta: number;
	duration: number;
}

interface CrossLineMoveArgs extends MoveArgs {
	fromLineId: string;
	targetLineId: string;
	targetTrack: WordTrack;
}

interface DuplicatePlan {
	updates: LineUpdate[];
	rejectedLineSynced: boolean;
}

type Readings = Map<LanguageSide, Map<string, LanguagePiece>>;

// -- Helpers ------------------------------------------------------------------

function moveSelection(root: LyricRoot, args: MoveArgs, splitChar: string) {
	return {
		rangeOf: timeRangeResolver(root.lines, root.groups, args.duration),
		selections: resolveAddresses(root.lines, args.addresses, splitChar),
	};
}

function shiftedWord(
	line: LyricLine,
	selection: ResolvedAddress,
	timeDelta: number,
	range: TimeRange,
	splitChar: string,
): WordTiming | null {
	const source = drawnSyllables(line, trackRole(selection.type), splitChar)[selection.wordIndex];
	if (!source) return null;
	const begin = Math.max(range.min, source.begin + timeDelta);
	const end = Math.min(range.max, source.end + timeDelta);
	return end <= begin ? null : cloneWord(source, { begin, end });
}

// Batch a side's readings so the complete track is copied just once. Held readings keep their last-write order.
function carryReading(readings: Readings, side: LanguageSide, id: string, piece: LanguagePiece | undefined) {
	if (!piece) return;
	const pieces = readings.get(side) ?? new Map<string, LanguagePiece>();
	pieces.set(id, piece);
	if (readings.size > 1) readings.delete(side);
	readings.set(side, pieces);
}

function withReadings(line: LyricLine, updates: Partial<LyricLine>, readings: Readings): Partial<LyricLine> {
	if (!readings.size) return updates;
	let languages = updates.languages ?? line.languages;
	for (const [side, pieces] of readings) languages = withAddedPieces(languages, side, Object.fromEntries(pieces));
	return { ...updates, languages };
}

function reorderUpdates(root: LyricRoot, args: MoveArgs, splitChar: string): LineUpdate[] {
	const { selections, rangeOf } = moveSelection(root, args, splitChar);
	const updates: LineUpdate[] = [];
	for (const [id, { first, mainIdxs, bgIdxs }] of selectionIndexesByLine(selections)) {
		const line = root.lines[first.lineIndex];
		const range = rangeOf(line);
		let edit: Partial<LyricLine> | null = null;
		if (mainIdxs.size) {
			const words = drawnSyllables(line, "main", splitChar);
			edit = mainTimingEdit(line, reorderWordTrack(words, mainIdxs, args.timeDelta, range));
		}
		if (bgIdxs.size) {
			const words = drawnSyllables(line, "bg", splitChar);
			const reordered = reorderWordTrack(words, bgIdxs, args.timeDelta, range);
			edit = manualBackgroundWordEdit(line, reordered, splitChar, edit ?? undefined);
		}
		if (edit) updates.push({ id, updates: edit });
	}
	return updates;
}

function duplicateTrack(line: LyricLine, side: LanguageSide, copies: WordTiming[], splitChar: string) {
	if (!copies.length) return null;
	const words = drawnSyllables(line, side, splitChar);
	if (copies.some((copy) => words.some((word) => boundsOverlap(copy, word)))) return null;
	return mergeWordsIntoTrack(words, copies, untimedSyllablesOf(line, side));
}

// Copies that land on a taken spot are dropped; a line-synced line cannot take word copies.
function planDuplicate(root: LyricRoot, args: MoveArgs, splitChar: string): DuplicatePlan {
	const { selections, rangeOf } = moveSelection(root, args, splitChar);
	// Preserve selection order and repeats: each selected occurrence gets a new ID.
	const byLine = new Map<LyricLine, ResolvedAddress[]>();
	for (const selection of selections) {
		const line = root.lines[selection.lineIndex];
		const selected = byLine.get(line);
		if (selected) selected.push(selection);
		else byLine.set(line, [selection]);
	}

	const updates: LineUpdate[] = [];
	let rejectedLineSynced = false;
	for (const [line, selected] of byLine) {
		const range = rangeOf(line);
		const copies: Record<WordTrack, WordTiming[]> = { word: [], bg: [] };
		const readings: Readings = new Map();
		for (const selection of selected) {
			const copy = shiftedWord(line, selection, args.timeDelta, range, splitChar);
			if (!copy) continue;
			const side = trackRole(selection.type);
			const id = newWordId();
			const piece = pieceOf(drawnPieces(line, side, splitChar), copy);
			copy.id = id;
			copies[selection.type].push(copy);
			carryReading(readings, side, copy.id, piece);
		}
		const words = duplicateTrack(line, "main", copies.word, splitChar);
		let edit = words && mainTimingEdit(line, words);
		if (words && !edit) rejectedLineSynced = true;
		const background = duplicateTrack(line, "bg", copies.bg, splitChar);
		if (background) edit = manualBackgroundWordEdit(line, background, splitChar, edit ?? undefined);
		if (edit) updates.push({ id: line.id, updates: withReadings(line, edit, readings) });
	}
	return { updates, rejectedLineSynced };
}

// -- Commands -----------------------------------------------------------------

// `report` receives the group lines the reorder made their instance's own.
function moveWords(args: MoveArgs, report?: (detachedIds: readonly string[]) => void): LyricCommand {
	return lineEditCommand(
		{ command: "move words", args: [args.timeDelta, ...args.addresses.map((address) => address.syllableId)] },
		(root, ctx) => {
			const reordered = reorderUpdates(root, args, ctx.splitChar);
			const { updates, detachedIds } = withReorderDetaches(root.lines, root.groups, reordered, ctx.splitChar);
			report?.(detachedIds);
			return updates;
		},
	);
}

// Across lines, and across tracks of one line. `report` receives the group lines the move made their instance's own.
function moveWordsAcrossLines(
	args: CrossLineMoveArgs,
	report?: (detachedIds: readonly string[]) => void,
): LyricCommand {
	return lineEditCommand(
		{
			command: "move words across lines",
			args: [args.targetLineId, args.targetTrack, args.timeDelta, ...args.addresses.map((a) => a.syllableId)],
		},
		(root, ctx) => {
			const { lines } = root;
			const targetIndex = resolveLineIndex(lines, args.targetLineId);
			const sourceIndex = resolveLineIndex(lines, args.fromLineId);
			if (targetIndex === undefined || sourceIndex === undefined) return [];
			const target = lines[targetIndex];
			const source = lines[sourceIndex];
			const { selections, rangeOf } = moveSelection(root, args, ctx.splitChar);
			const range = rangeOf(target);
			const moves: WordMove[] = [];
			for (const selection of selections) {
				if (selection.lineIndex !== sourceIndex) continue;
				const word = shiftedWord(source, selection, args.timeDelta, range, ctx.splitChar);
				if (!word) continue;
				moves.push({
					sourceLineId: source.id,
					sourceWordIndex: selection.wordIndex,
					sourceTrack: selection.type,
					targetLineId: target.id,
					targetTrack: args.targetTrack,
					word,
				});
			}
			if (moves.length === 0) return [];
			const result = applyWordMoveAcrossLines(lines, moves, rangeOf, ctx.splitChar, ctx.backgroundSeparator);
			if (!result.ok) return refused({ reason: "move", reject: result.reject });
			report?.(result.detachedIds);

			// A moved word keeps its id, so its reading is written under that id on the side it lands on.
			const readings: Readings = new Map();
			for (const { sourceTrack, targetTrack, word } of moves) {
				const piece = pieceOf(drawnPieces(source, trackRole(sourceTrack), ctx.splitChar), word);
				carryReading(readings, trackRole(targetTrack), word.id, piece);
			}
			return result.updates.map((update) =>
				update.id === target.id ? { id: target.id, updates: withReadings(target, update.updates, readings) } : update,
			);
		},
	);
}

// `report` receives the committed plan, so the caller never plans a second time.
function duplicateWords(args: MoveArgs, report?: (plan: DuplicatePlan) => void): LyricCommand {
	return lineEditCommand(
		{ command: "duplicate words", args: [args.timeDelta, ...args.addresses.map((address) => address.syllableId)] },
		(root, ctx) => {
			const plan = planDuplicate(root, args, ctx.splitChar);
			report?.(plan);
			return plan.updates;
		},
	);
}

// -- Exports ------------------------------------------------------------------

export { duplicateWords, moveWords, moveWordsAcrossLines };
