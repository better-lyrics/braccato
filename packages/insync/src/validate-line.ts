import type { SavedLine } from "./saved-line";
import { type TrackRule, checkSpan, checkSyllables, isWarningRule } from "./validate-track";

// -- Types --------------------------------------------------------------------

type LineRule = TrackRule | "span-and-syllable-times" | "duplicate-id" | "track-order";

interface LineFinding {
	track: number;
	syllable?: number;
	rule: LineRule;
}

interface LineReport {
	errors: LineFinding[];
	warnings: LineFinding[];
}

// -- Validation ---------------------------------------------------------------

// Duplicate ids and track order are reported before any timing issues.
function validateLine(line: SavedLine): LineReport {
	const report: LineReport = { errors: [], warnings: [] };
	const add = (track: number, rule: LineRule, syllable?: number) => {
		const findings = isWarningRule(rule) ? report.warnings : report.errors;
		findings.push({ track, ...(syllable !== undefined && { syllable }), rule });
	};
	const seen = new Set<string>();
	const see = (id: string | undefined, track: number, syllable?: number) => {
		if (id === undefined) return;
		if (seen.has(id)) add(track, "duplicate-id", syllable);
		seen.add(id);
	};
	line.tracks.forEach((track, index) => {
		see(track.id, index);
		track.syllables.forEach((syllable, at) => see(syllable.id, index, at));
	});
	line.tracks.forEach((track, index) => {
		if (track.role !== (index === 0 ? "main" : "bg") || index > 1) add(index, "track-order");
	});
	line.tracks.forEach(({ span, syllables }, index) => {
		const finding = (rule: LineRule, at?: number) => add(index, rule, at);
		if (span) {
			checkSpan(span[0], span[1], finding, undefined, span.every(Number.isFinite));
			if (syllables.some((syllable) => syllable.span)) finding("span-and-syllable-times");
		}
		checkSyllables(syllables, "saved", finding);
	});
	return report;
}

// -- Exports ------------------------------------------------------------------

export { validateLine };
