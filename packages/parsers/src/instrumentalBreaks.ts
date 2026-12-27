import type { Lyric } from "./types.js";

const DEFAULT_INSTRUMENTAL_GAP_MS = 5000;

export interface InstrumentalBreakOptions {
	/** Silence longer than this becomes an instrumental line. Defaults to 5000. */
	instrumentalGapMs?: number;
}

/**
 * Turn the silences between lines into explicit instrumental lyrics, so a renderer has something to
 * show during an intro, a solo or an outro instead of holding the last sung line on screen.
 *
 * `songDurationMs` is only needed for the outro. Intro and inter-line gaps are computed from the
 * lines themselves, so passing 0 still yields those.
 */
export function insertInstrumentalBreaks(
	lyrics: Lyric[],
	songDurationMs: number,
	gapThreshold: number = DEFAULT_INSTRUMENTAL_GAP_MS,
): Lyric[] {
	if (lyrics.length === 0) return lyrics;

	const result: Lyric[] = [];

	let end = 0;
	const fillUntil = (start: number) => {
		const durationMs = start - end;
		if (durationMs > gapThreshold) {
			result.push({ startTimeMs: end, durationMs, words: "", parts: [], isInstrumental: true });
		}
	};
	for (const lyric of lyrics) {
		fillUntil(lyric.startTimeMs);
		result.push(lyric);
		end = lyric.startTimeMs + lyric.durationMs;
	}
	fillUntil(songDurationMs);

	return result;
}
