import type { LineUpdate, LyricLine } from "./line";
import { drawnSyllables } from "./line-drawn-track";
import { mainWordsEdit, manualBackgroundWordEdit } from "./line-lane-word-edits";
import { mainTrack, trackRole } from "./line-track";
import { withMainTrack, withTrackSpan } from "./line-track-writes";
import {
	STRETCH_EPS,
	type StretchClampOptions,
	type StretchSelectionRef,
	type StretchTargets,
	deriveBounds,
	resolveStretchTargets,
} from "./selection-stretch-targets";

// -- Types ---------------------------------------------------------------------

interface StretchResult {
	appliedFactor: number;
	updates: Array<{ id: string; updates: Partial<LyricLine> }>;
}

// -- Mapping -------------------------------------------------------------------

// Applies the affine map newX = anchorTime + (x - anchorTime) * k to already
// resolved targets. Pure geometry, no resolve and no clamp, so a drag can call
// it every frame with only k changing.
function mapStretchTargets(
	targets: StretchTargets,
	k: number,
	anchorTime: number,
	splitChar: string,
): StretchResult["updates"] {
	const mapTime = (x: number) => anchorTime + (x - anchorTime) * k;

	// Merge all track updates of one line into a single entry so
	// the stretch command never receives duplicate ids.
	const updatesByLine = new Map<string, LineUpdate>();
	for (const { line, type, indices } of targets.tracks.values()) {
		const words = drawnSyllables(line, trackRole(type), splitChar);
		if (words.length === 0) continue;
		const updatedWords = words.slice();
		for (const i of indices) {
			const word = words[i];
			if (word) updatedWords[i] = { ...word, begin: mapTime(word.begin), end: mapTime(word.end) };
		}
		const previous = updatesByLine.get(line.id)?.updates;
		const updates =
			type === "word"
				? mainWordsEdit(line, updatedWords, previous)
				: manualBackgroundWordEdit(line, updatedWords, splitChar, previous);
		updatesByLine.set(line.id, { id: line.id, updates });
	}
	for (const target of targets.lineSynced) {
		const line = { ...target.line, ...updatesByLine.get(target.id)?.updates };
		const span = withTrackSpan(mainTrack(line), mapTime(target.begin), mapTime(target.end));
		updatesByLine.set(target.id, { id: target.id, updates: { tracks: withMainTrack(line, span).tracks } });
	}

	return [...updatesByLine.values()];
}

// -- Public API ----------------------------------------------------------------

// Maps the selected words (and any line-synced rows riding along) affinely
// around the anchor. The requested factor is clamped to the feasible interval
// derived from non-selected neighbours, minWordDuration and the audio bounds.
function stretchSelections(
	rawLines: LyricLine[],
	selections: ReadonlyArray<StretchSelectionRef>,
	requestedFactor: number,
	options: StretchClampOptions,
	splitChar: string,
): StretchResult {
	const noop: StretchResult = { appliedFactor: 1, updates: [] };
	if (!Number.isFinite(requestedFactor) || requestedFactor <= 0) return noop;

	const targets = resolveStretchTargets(rawLines, selections, splitChar);
	if (!targets) return noop;
	const bounds = deriveBounds(targets, options, splitChar);
	if (!bounds) return noop;

	const k = Math.min(Math.max(requestedFactor, bounds.kLo), bounds.kHi);
	if (!Number.isFinite(k) || Math.abs(k - 1) < STRETCH_EPS) return noop;

	return { appliedFactor: k, updates: mapStretchTargets(targets, k, bounds.anchorTime, splitChar) };
}

// -- Exports -------------------------------------------------------------------

export { mapStretchTargets, stretchSelections };
