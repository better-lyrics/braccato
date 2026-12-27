import type { SavedSyllable } from "./saved-line";
import type { SyllableTrack } from "./track";

// -- Types --------------------------------------------------------------------

type TrackRule =
	| "empty-text"
	| "non-finite-time"
	| "negative-begin"
	| "begin-after-end"
	| "last-joins-next"
	| "overlaps-previous";

interface TrackFinding {
	index: number;
	rule: TrackRule;
}

interface TrackReport {
	errors: TrackFinding[];
	warnings: TrackFinding[];
}

// -- Rules --------------------------------------------------------------------

// Imported files bring reversed and overlapping spans in and they are kept, so they warn and never refuse.
const WARNING_RULES: ReadonlySet<string> = new Set<TrackRule>(["begin-after-end", "overlaps-previous"]);

function isWarningRule(rule: string): boolean {
	return WARNING_RULES.has(rule);
}

// -- Validation ---------------------------------------------------------------

// Ignore a non-finite time when checking the next syllable against its predecessor.
function checkSpan(
	begin: number,
	end: number,
	add: (rule: TrackRule) => void,
	previousEnd?: number,
	finite = Number.isFinite(begin) && Number.isFinite(end),
): number | undefined {
	if (!finite) {
		add("non-finite-time");
		return previousEnd;
	}
	if (begin < 0) add("negative-begin");
	if (begin > end) add("begin-after-end");
	if (previousEnd !== undefined && begin < previousEnd) add("overlaps-previous");
	return end;
}

function checkSyllables(
	track: SyllableTrack | readonly SavedSyllable[],
	source: "saved" | "track",
	report: (rule: TrackRule, index: number) => void,
): void {
	let previousEnd: number | undefined;
	let index = 0;
	const add = (rule: TrackRule) => report(rule, index);
	for (; index < track.length; index++) {
		if (!(index in track)) continue;
		const { text, span, joinsNext } = track[index];
		if (text === "") add("empty-text");
		if (span) previousEnd = checkSpan(span[0], span[1], add, previousEnd, span.every(Number.isFinite));
		if (index === track.length - 1 && (source === "saved" ? joinsNext === true : joinsNext)) add("last-joins-next");
	}
}

function validateTrack(track: SyllableTrack): TrackReport {
	const errors: TrackFinding[] = [];
	const warnings: TrackFinding[] = [];
	checkSyllables(track, "track", (rule, index) => (isWarningRule(rule) ? warnings : errors).push({ index, rule }));
	return { errors, warnings };
}

// -- Exports ------------------------------------------------------------------

export { checkSpan, checkSyllables, isWarningRule, validateTrack };
export type { TrackRule };
