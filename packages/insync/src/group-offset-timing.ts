import { withReadingsOf } from "./language-pieces";
import type { LineTrack, LineUpdate, LyricLine } from "./line";
import { backgroundTrack, isSpanTimed, mainTrack, timedSyllables } from "./line-track";
import { withMainTrack, withRoleTrack, withTrackSpan, withTrackWords, withoutTrackTiming } from "./line-track-writes";
import { isStructurallyEqual } from "./structural-equal";
import type { Bounds } from "./word-bounds";
import { newWordId } from "./word-id";

// -- Timing fields ------------------------------------------------------------

// A copy has its source's structure, so the timed words land on the target's syllables in order and keep their ids.
function offsetTrack<T extends LineTrack>(source: LineTrack | undefined, offset: number, target: T): T {
	const words = timedSyllables(source);
	if (words.length) {
		const keep = target.syllables.length >= words.length;
		return withTrackWords(
			target,
			words.map((word, index) => ({
				...word,
				id: keep ? target.syllables[index].id : newWordId(),
				begin: word.begin + offset,
				end: word.end + offset,
			})),
		);
	}
	if (source && isSpanTimed(source)) return withTrackSpan(target, source.begin + offset, source.end + offset);
	return withoutTrackTiming(target);
}

function offsetTiming(source: LyricLine, offset: number, target: LyricLine): LyricLine {
	const main = withMainTrack(target, offsetTrack(mainTrack(source), offset, mainTrack(target)));
	const sourceBackground = backgroundTrack(source);
	if (!backgroundTrack(main) && !timedSyllables(sourceBackground).length) return main;
	return withRoleTrack(main, "bg", (track) => offsetTrack(sourceBackground, offset, track));
}

// The copied syllables bring their readings, as words carrying them always did.
function offsetTimingFields(source: LyricLine, offset: number, target: LyricLine): LineUpdate["updates"] {
	const timed = offsetTiming(source, offset, target);
	const languages = withReadingsOf(timed, source);
	return {
		tracks: timed.tracks,
		languages: isStructurallyEqual(languages, target.languages) ? target.languages : languages,
	};
}

// -- Bounds -------------------------------------------------------------------

function anyTime(updates: LineUpdate["updates"], test: (time: Bounds) => boolean): boolean {
	return !!updates.tracks?.some((track) => (isSpanTimed(track) && test(track)) || timedSyllables(track).some(test));
}

function hasNegativeTime(updates: LineUpdate["updates"]): boolean {
	return anyTime(updates, (time) => time.begin < 0);
}

function endsAfter(updates: LineUpdate["updates"], songEnd: number): boolean {
	return anyTime(updates, (time) => time.end > songEnd);
}

// -- Exports ------------------------------------------------------------------

export { endsAfter, hasNegativeTime, offsetTimingFields };
