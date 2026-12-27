import { type BackgroundSeparator, type BarePair, barePair, framedPair, isOneGroup } from "./background-vocal-brackets";
import type { TimeRange } from "./group-shared-timing";
import type { LineUpdate, LyricLine, Syllable, TrackRole } from "./line";
import { drawnSyllables } from "./line-drawn-track";
import { manualBackgroundWordEdit } from "./line-lane-word-edits";
import { isLineSynced } from "./line-predicates";
import { trackText } from "./line-text";
import { backgroundTrack, isSpanTimed, trackOf, trackRole, untimedSyllablesOf } from "./line-track";
import { mainTimingEdit, withRoleTrack, withTrackSyllables } from "./line-track-writes";
import { mergeWordsIntoTrack } from "./word-merge-track";
import { linesLeavingTheirTemplate } from "./word-move-template-detach";
import { boundsOverlap } from "./word-overlap";
import { resolveOverlapsForward, trimTrailingSpaceFromLast } from "./word-spaces";
import type { WordTiming } from "./word-timing";

// -- Types --------------------------------------------------------------------

type WordTrackKind = "word" | "bg";

interface WordMove {
	sourceLineId: string;
	sourceWordIndex: number;
	sourceTrack: WordTrackKind;
	targetLineId: string;
	targetTrack: WordTrackKind;
	word: WordTiming;
}

type MoveRejectReason = "line-synced-target" | "line-synced-source" | "overlap";

// `detachedIds` are group lines a move to or from another instance made their instance's own.
type MoveResult = { ok: true; updates: LineUpdate[]; detachedIds: string[] } | { ok: false; reject: MoveRejectReason };

interface TrackMoves {
	removed: Set<number>;
	incoming: WordTiming[];
	latestEnd: number;
	source?: LyricLine;
	ownPair?: BarePair<Syllable>;
	sourcePairs?: Set<BarePair<Syllable>>;
}

type LineMoves = Partial<Record<WordTrackKind, TrackMoves>>;

// -- Validation ---------------------------------------------------------------

function validateMoves(moves: WordMove[], linesById: Map<string, LyricLine>, splitChar: string): MoveResult | null {
	let previous: WordTiming[] | undefined;
	let latestEnd = Number.NEGATIVE_INFINITY;
	for (const move of moves) {
		const source = linesById.get(move.sourceLineId);
		const target = linesById.get(move.targetLineId);
		if (!source || !target) return { ok: false, reject: "overlap" };
		if (move.targetTrack === "word" && isLineSynced(target) && target.id !== source.id) {
			return { ok: false, reject: "line-synced-target" };
		}
		const words = drawnSyllables(target, trackRole(move.targetTrack), splitChar);
		if (previous === words && move.word.begin >= latestEnd) continue;
		previous = words;
		latestEnd = Number.NEGATIVE_INFINITY;
		for (const existing of words) {
			if (boundsOverlap(move.word, existing)) return { ok: false, reject: "overlap" };
			if (existing.end > latestEnd) latestEnd = existing.end;
		}
	}
	return null;
}

// -- Plan -> Updates ----------------------------------------------------------

// A lane that reads as one pair keeps the pair around the syllables it keeps, and its words move out bare.
function framedTrack(
	line: LyricLine,
	role: TrackRole,
	splitChar: string,
	separator: BackgroundSeparator,
): BarePair<Syllable> | undefined {
	const track = trackOf(line, role);
	if (!track || isSpanTimed(track)) return undefined;
	if (!isOneGroup(trackText(track, splitChar).trim())) return undefined;
	return barePair(track.syllables, separator);
}

function planMoves(
	moves: readonly WordMove[],
	linesById: Map<string, LyricLine>,
	splitChar: string,
	separator: BackgroundSeparator,
): Map<string, LineMoves> | null {
	const plans = new Map<string, LineMoves>();
	function trackMoves(lineId: string, type: WordTrackKind): TrackMoves {
		let line = plans.get(lineId);
		if (!line) {
			line = {};
			plans.set(lineId, line);
		}
		line[type] ??= { removed: new Set(), incoming: [], latestEnd: Number.NEGATIVE_INFINITY };
		return line[type];
	}

	for (const { sourceLineId, sourceTrack, sourceWordIndex, targetLineId, targetTrack, word } of moves) {
		const to = trackMoves(targetLineId, targetTrack);
		// A word beyond every earlier end cannot overlap. Keep insertion order even for out-of-order drags.
		if (word.begin < to.latestEnd && to.incoming.some((other) => boundsOverlap(other, word))) return null;
		if (word.end > to.latestEnd) to.latestEnd = word.end;

		const from = trackMoves(sourceLineId, sourceTrack);
		if (!from.removed.size) {
			from.source = linesById.get(sourceLineId);
			from.ownPair = from.source && framedTrack(from.source, trackRole(sourceTrack), splitChar, separator);
		}
		from.removed.add(sourceWordIndex);
		const bare = from.ownPair?.syllables[sourceWordIndex];
		to.incoming.push(bare ? { ...word, text: bare.text } : word);
		if (targetTrack === "bg" && from.ownPair) {
			to.sourcePairs ??= new Set();
			to.sourcePairs.add(from.ownPair);
		}
	}
	return plans;
}

// Framed background words landing on a line with no background keep one pair there, as extraction would write it.
function incomingPair(sources: Set<BarePair<Syllable>> | undefined, separator: BackgroundSeparator) {
	if (!sources) return undefined;
	const pairs = [...sources];
	if (pairs.length === 1) return pairs[0];
	const sourceEnds = separator === "comma" ? pairs.slice(0, -1).flatMap((pair) => pair.syllables.at(-1)?.id ?? []) : [];
	return {
		syllables: pairs.flatMap((pair) => pair.syllables),
		partEnds: new Set([...pairs.flatMap((pair) => [...pair.partEnds]), ...sourceEnds]),
	};
}

function withRoleSyllables(
	line: LyricLine,
	role: TrackRole,
	syllables: (track: readonly Syllable[]) => Syllable[],
): LyricLine {
	if (!trackOf(line, role)) return line;
	return withRoleTrack(line, role, (track) => withTrackSyllables(track, syllables(track.syllables)));
}

function framedEdit(
	line: LyricLine,
	updates: Partial<LyricLine>,
	role: TrackRole,
	pair: BarePair<Syllable>,
	incoming: WordTiming[] | undefined,
) {
	if (!updates.tracks) return updates;
	const moved = new Set(incoming?.map((word) => word.id));
	const framed = withRoleSyllables({ ...line, ...updates }, role, (syllables) => framedPair(syllables, pair, moved));
	return { ...updates, tracks: framed.tracks };
}

// A missing result leaves the lane alone. An empty array removes its last timed word.
function movedWords(
	line: LyricLine,
	role: TrackRole,
	moves: TrackMoves | undefined,
	rangeEnd: number,
	splitChar: string,
): WordTiming[] | undefined {
	if (!moves) return undefined;
	const { removed, incoming } = moves;
	const words = drawnSyllables(line, role, splitChar);
	const kept =
		removed.size && words.length ? trimTrailingSpaceFromLast(words.filter((_, i) => !removed.has(i))) : words;
	if (!incoming.length) return kept === words ? undefined : kept;
	const merged = mergeWordsIntoTrack(kept, incoming, untimedSyllablesOf(line, role), { keepWordsWhole: true });
	return resolveOverlapsForward(merged, rangeEnd);
}

function lineUpdateFor(
	original: LyricLine,
	moves: LineMoves,
	rangeEnd: number,
	splitChar: string,
	separator: BackgroundSeparator,
): Partial<LyricLine> | null {
	const ownPair = (lane: TrackMoves, role: TrackRole) =>
		lane.source === original ? lane.ownPair : framedTrack(original, role, splitChar, separator);
	const mainPair = moves.word?.removed.size ? ownPair(moves.word, "main") : undefined;
	const ownBg = moves.bg && ownPair(moves.bg, "bg");
	const pair =
		ownBg ?? (backgroundTrack(original)?.syllables.length ? undefined : incomingPair(moves.bg?.sourcePairs, separator));
	const bareMain = mainPair ? withRoleSyllables(original, "main", () => mainPair.syllables) : original;
	const line = ownBg ? withRoleSyllables(bareMain, "bg", () => ownBg.syllables) : bareMain;

	const words = movedWords(line, "main", moves.word, rangeEnd, splitChar);
	const background = movedWords(line, "bg", moves.bg, rangeEnd, splitChar);
	let updates = words ? mainTimingEdit(line, words) : {};
	if (!updates) return null;
	if (background) updates = manualBackgroundWordEdit(line, background, splitChar, updates);
	if (mainPair) updates = framedEdit(line, updates, "main", mainPair, moves.word?.incoming);
	return pair ? framedEdit(line, updates, "bg", pair, moves.bg?.incoming) : updates;
}

// -- Entry point --------------------------------------------------------------

function applyWordMoveAcrossLines(
	lines: readonly LyricLine[],
	moves: WordMove[],
	rangeOf: (line: LyricLine) => TimeRange,
	splitChar: string,
	separator: BackgroundSeparator,
): MoveResult {
	if (moves.length === 0) return { ok: true, updates: [], detachedIds: [] };

	const linesById = new Map<string, LyricLine>();
	for (const line of lines) linesById.set(line.id, line);

	const validation = validateMoves(moves, linesById, splitChar);
	if (validation) return validation;
	const plans = planMoves(moves, linesById, splitChar, separator);
	if (!plans) return { ok: false, reject: "overlap" };

	const leaving = linesLeavingTheirTemplate(lines, moves, linesById);
	const updates: LineUpdate[] = [];
	for (const line of lines) {
		const plan = plans.get(line.id);
		if (!plan) {
			if (leaving.has(line.id)) updates.push({ id: line.id, updates: { detached: true } });
			continue;
		}
		const lineUpdates = lineUpdateFor(line, plan, rangeOf(line).max, splitChar, separator);
		if (!lineUpdates) return { ok: false, reject: "line-synced-source" };
		if (Object.keys(lineUpdates).length === 0) continue;
		updates.push({ id: line.id, updates: leaving.has(line.id) ? { ...lineUpdates, detached: true } : lineUpdates });
	}

	return { ok: true, updates, detachedIds: updates.flatMap((update) => (leaving.has(update.id) ? [update.id] : [])) };
}

// -- Exports ------------------------------------------------------------------

export type { MoveRejectReason, WordMove };
export { applyWordMoveAcrossLines };
