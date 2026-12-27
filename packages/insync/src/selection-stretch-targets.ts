import type { TimeRange } from "./group-shared-timing";
import type { LyricLine } from "./line";
import { drawnSyllables } from "./line-drawn-track";
import { isWordSynced } from "./line-predicates";
import { isSpanTimed, mainTrack, trackRole } from "./line-track";
import { lineLookup } from "./selection-resolve";
import type { Bounds } from "./word-bounds";
import { expandSelectionToGroupmates } from "./word-syllable-groups";
import type { WordTiming } from "./word-timing";

// -- Types ---------------------------------------------------------------------

// A line-synced row: its line and the span it is timed by.
interface LineSpanTarget extends Bounds {
	line: LyricLine;
	id: string;
}

interface StretchSelectionRef {
	lineId: string;
	type: "word" | "bg";
	wordIndex: number;
}

// "start" pins the selection's earliest time (drag the right edge),
// "end" pins its latest time (drag the left edge).
type StretchAnchor = "start" | "end";

interface StretchClampOptions {
	rangeOf: (line: LyricLine) => TimeRange;
	minWordDuration: number;
	anchor?: StretchAnchor;
}

// A track is one word array of one line: (lineId × "word" | "bg").
interface SelectedTrack {
	line: LyricLine;
	type: "word" | "bg";
	indices: Set<number>;
}

interface StretchTargets {
	tracks: Map<string, SelectedTrack>;
	lineSynced: LineSpanTarget[];
}

// -- Constants -----------------------------------------------------------------

// Floats at flush boundaries: clamps use inclusive bounds with an epsilon so a
// "grow to exactly touch the neighbour" request applies instead of shying off
// by a rounding error.
const STRETCH_EPS = 1e-6;

// -- Target resolution ---------------------------------------------------------

// Consecutive selections usually share a lane. Reuse its block list and index set until the lane changes.
// Nudges collect joined words in selection order. Stretch grips keep the exact subrange, even within a joined CJK line.
function selectedTracks(
	lines: LyricLine[],
	selections: readonly StretchSelectionRef[],
	splitChar: string,
	onSpan?: (selection: StretchSelectionRef, line: LyricLine, span: Bounds) => void,
	joinedWords?: StretchSelectionRef[],
): Map<string, SelectedTrack> {
	const selectedLine = lineLookup(lines, selections.length);
	const tracks = new Map<string, SelectedTrack>();
	let spans: Set<string> | undefined;
	let track: SelectedTrack | undefined;
	let words: WordTiming[] = [];
	const inRange = (words: WordTiming[], index: number) =>
		joinedWords ? index >= 0 && index < words.length : words[index] !== undefined;
	for (const selection of selections) {
		const { lineId, type, wordIndex } = selection;
		if (!track || track.line.id !== lineId || track.type !== type) {
			const line = selectedLine(lineId);
			if (!line) continue;
			if (onSpan && type !== "bg" && !isWordSynced(line)) {
				const main = mainTrack(line);
				if (isSpanTimed(main) && !spans?.has(lineId)) {
					spans ??= new Set();
					spans.add(lineId);
					onSpan(selection, line, main);
				}
				continue;
			}
			const drawn = drawnSyllables(line, trackRole(type), splitChar);
			if (!inRange(drawn, wordIndex)) continue;
			words = drawn;
			const key = `${lineId}:${type}`;
			track = tracks.get(key);
			if (!track) {
				track = { line, type, indices: new Set() };
				tracks.set(key, track);
			}
		} else if (!inRange(words, wordIndex)) continue;
		if (!joinedWords) {
			track.indices.add(wordIndex);
			continue;
		}
		if (track.indices.has(wordIndex)) continue;
		if (!Number.isInteger(wordIndex)) {
			for (const index of expandSelectionToGroupmates(words, [wordIndex])) {
				if (track.indices.has(index)) continue;
				track.indices.add(index);
				joinedWords.push({ lineId, type, wordIndex: index });
			}
			continue;
		}
		let start = wordIndex;
		while (start > 0 && words[start - 1].joinsNext) start--;
		for (let i = start; i < words.length; i++) {
			track.indices.add(i);
			joinedWords.push({ lineId, type, wordIndex: i });
			if (!words[i].joinsNext) break;
		}
	}
	return tracks;
}

function resolveStretchTargets(
	rawLines: LyricLine[],
	selections: ReadonlyArray<StretchSelectionRef>,
	splitChar: string,
): StretchTargets | null {
	const lineSynced: LineSpanTarget[] = [];
	const tracks = selectedTracks(rawLines, selections, splitChar, (_, line, { begin, end }) => {
		lineSynced.push({ line, id: line.id, begin, end });
	});
	return tracks.size || lineSynced.length ? { tracks, lineSynced } : null;
}

function isFiniteWord(word: WordTiming | undefined): word is WordTiming {
	return !!word && Number.isFinite(word.begin) && Number.isFinite(word.end);
}

// Iterate finite selected words in selection order for the Timeline grips.
function* selectedFiniteWords(
	targets: StretchTargets,
	splitChar: string,
): Generator<{ track: SelectedTrack; words: WordTiming[]; idx: number; word: WordTiming }> {
	for (const track of targets.tracks.values()) {
		const words = drawnSyllables(track.line, trackRole(track.type), splitChar);
		for (const idx of track.indices) {
			const word = words[idx];
			if (!isFiniteWord(word)) continue;
			yield { track, words, idx, word };
		}
	}
}

// Outer time bounds of the selection: t0 = earliest begin, t1 = latest end over
// the finite selected word blocks (count of them). Word blocks define the grips;
// a purely line-synced selection (no word blocks) falls back to its rows so the
// plain mapping API still has extremes.
function selectionExtremes(
	targets: StretchTargets,
	splitChar: string,
): {
	t0: number;
	t1: number;
	count: number;
	hasWords: boolean;
} {
	let t0 = Number.POSITIVE_INFINITY;
	let t1 = Number.NEGATIVE_INFINITY;
	let count = 0;
	// Avoid allocating a generator result and grip metadata for each selected word.
	for (const { line, type, indices } of targets.tracks.values()) {
		const words = drawnSyllables(line, trackRole(type), splitChar);
		for (const index of indices) {
			const word = words[index];
			if (!isFiniteWord(word)) continue;
			count++;
			if (word.begin < t0) t0 = word.begin;
			if (word.end > t1) t1 = word.end;
		}
	}
	const hasWords = count > 0;
	if (!hasWords) {
		for (const line of targets.lineSynced) {
			if (line.begin < t0) t0 = line.begin;
			if (line.end > t1) t1 = line.end;
		}
	}
	return { t0, t1, count, hasWords };
}

// -- Constraint derivation -----------------------------------------------------

// Every selected item maps affinely around the anchor A: newX = A + (x - A) * k
// with k > 0, which is strictly increasing, so selected items can never start
// overlapping each other. Only non-selected neighbours and the line's time
// range constrain k (per item, b = begin, e = end, L = left neighbour end or
// range start, R = right neighbour begin or range end):
//   min duration         k >= minWordDuration / (e - b)
//   grow past L (b < A)  k <= (A - L) / (A - b)
//   grow past R (e > A)  k <= (R - A) / (e - A)
//   shrink across L      k >= (L - A) / (b - A)   [b > A, L > A]
//   shrink across R      k >= (A - R) / (A - e)   [e < A, R < A]
// At k = 1 every bound is satisfied for valid input, so 1 is always feasible
// unless a word already sits below minWordDuration.
interface FactorBounds {
	kLo: number;
	kHi: number;
}

function limitFactor(
	bounds: FactorBounds,
	anchorTime: number,
	minWordDuration: number,
	{ begin: b, end: e }: Bounds,
	left: number,
	right: number,
): void {
	if (e - b > STRETCH_EPS) bounds.kLo = Math.max(bounds.kLo, minWordDuration / (e - b));
	if (b > anchorTime + STRETCH_EPS && left > anchorTime + STRETCH_EPS) {
		bounds.kLo = Math.max(bounds.kLo, (left - anchorTime) / (b - anchorTime));
	}
	if (b < anchorTime - STRETCH_EPS) bounds.kHi = Math.min(bounds.kHi, (anchorTime - left) / (anchorTime - b));
	if (e > anchorTime + STRETCH_EPS) bounds.kHi = Math.min(bounds.kHi, (right - anchorTime) / (e - anchorTime));
	if (e < anchorTime - STRETCH_EPS && right < anchorTime - STRETCH_EPS) {
		bounds.kLo = Math.max(bounds.kLo, (anchorTime - right) / (anchorTime - e));
	}
}

function deriveBounds(
	targets: StretchTargets,
	options: StretchClampOptions,
	splitChar: string,
): { t0: number; t1: number; anchorTime: number; kLo: number; kHi: number } | null {
	// Non-finite range ends (streams without metadata) or corrupt timings must not
	// leak NaN into the factor: every bound below is checked before use.
	if (!Number.isFinite(options.minWordDuration)) return null;

	const { t0, t1 } = selectionExtremes(targets, splitChar);

	const span = t1 - t0;
	if (!Number.isFinite(t0) || !Number.isFinite(t1) || span <= STRETCH_EPS) return null;
	const anchorTime = options.anchor === "end" ? t1 : t0;

	const bounds: FactorBounds = { kLo: 0, kHi: Number.POSITIVE_INFINITY };

	// Each contiguous run shares both unselected neighbours. Find them once per run.
	for (const track of targets.tracks.values()) {
		const words = drawnSyllables(track.line, trackRole(track.type), splitChar);
		const range = options.rangeOf(track.line);
		for (const start of track.indices) {
			if (track.indices.has(start - 1)) continue;
			let after = start + 1;
			while (after < words.length && track.indices.has(after)) after++;
			const leftLimit = words[start - 1]?.end ?? range.min;
			const rightLimit = words[after]?.begin ?? range.max;
			for (let index = start; index < after; index++) {
				const word = words[index];
				if (!isFiniteWord(word)) continue;
				if (!Number.isFinite(range.max)) return null;
				limitFactor(bounds, anchorTime, options.minWordDuration, word, leftLimit, rightLimit);
			}
		}
	}

	// Line-synced rows: same affine map on begin/end. Rows may overlap in time,
	// so only min-duration and the row's time range apply.
	for (const line of targets.lineSynced) {
		if (!Number.isFinite(line.begin) || !Number.isFinite(line.end)) continue;
		const range = options.rangeOf(line.line);
		if (!Number.isFinite(range.max)) return null;
		limitFactor(bounds, anchorTime, options.minWordDuration, line, range.min, range.max);
	}

	if (bounds.kLo > bounds.kHi + STRETCH_EPS) return null;
	return { t0, t1, anchorTime, ...bounds };
}

// -- Exports -------------------------------------------------------------------

export {
	deriveBounds,
	isFiniteWord,
	resolveStretchTargets,
	selectedFiniteWords,
	selectedTracks,
	selectionExtremes,
	STRETCH_EPS,
};
export type { SelectedTrack, StretchAnchor, StretchClampOptions, StretchSelectionRef, StretchTargets };
