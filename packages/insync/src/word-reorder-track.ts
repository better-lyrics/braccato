import type { TimeRange } from "./group-shared-timing";
import { mergeWordsIntoTrack } from "./word-merge-track";
import { resolveOverlapsForward } from "./word-spaces";
import type { WordTiming } from "./word-timing";

// -- Functions ----------------------------------------------------------------

// Reorders a word track by pulling the dragged words out, shifting them by
// timeDelta, and re-inserting them via mergeWordsIntoTrack. Word and syllable
// boundaries are re-derived from the new positions rather than carried along
// with the stale trailing-space pattern, so a word that changes order with a
// neighbor cannot fuse into it.
function reorderWordTrack(
	track: WordTiming[],
	draggedIndices: ReadonlySet<number>,
	timeDelta: number,
	range: TimeRange,
): WordTiming[] {
	let earliest = Number.POSITIVE_INFINITY;
	let latest = Number.NEGATIVE_INFINITY;
	const dragged: WordTiming[] = [];
	const rest: WordTiming[] = [];
	track.forEach((word, index) => {
		if (draggedIndices.has(index)) {
			earliest = Math.min(earliest, word.begin);
			latest = Math.max(latest, word.end);
			dragged.push({ ...word });
		} else rest.push({ ...word });
	});

	// The dragged words move as one block, so clamping never reorders them.
	const delta = Math.max(range.min - earliest, Math.min(range.max - latest, timeDelta));
	for (const word of dragged) {
		word.begin += delta;
		word.end += delta;
	}
	return resolveOverlapsForward(mergeWordsIntoTrack(rest, dragged, [], { keepWordsWhole: true }), range.max);
}

// -- Exports ------------------------------------------------------------------

export { reorderWordTrack };
