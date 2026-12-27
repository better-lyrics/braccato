import type {
	BackgroundLanguage,
	LanguagePieces,
	LanguageSide,
	LineLanguage,
	TransliterationAlignmentStatus,
} from "./language";
import { lineTransliteration, withLanguages } from "./language-line-languages";
import { hasReadings, mappedTransliteration, slicedPieces, trackPieces } from "./language-pieces";
import { withPiecesOn, withSidePieces, withTrackPieces } from "./language-side-pieces";
import {
	normalizeTransliterationForEditing,
	sourceWordCount,
	splitTransliterationAtBoundaries,
	timingLexicalWordGroups,
	transliterationWordGroups,
	twoSpaceSeparatorRegions,
} from "./language-transliteration-format";
import type { LyricLine } from "./line";
import { backgroundText, lineText } from "./line-text";
import { roleWords } from "./line-track";
import { spacedText } from "./word-spaced-words";
import type { WordTiming } from "./word-timing";

interface TransliterationAlignmentPlan {
	pieces: LanguagePieces | undefined;
	status: TransliterationAlignmentStatus;
	message?: string;
}

interface TextRegion {
	start: number;
	end: number;
}

let graphemeSegmenter: Intl.Segmenter | undefined;

function visibleGraphemeBoundaries(value: string, separators: TextRegion[]): number[] {
	const candidates: number[] = [];
	let run = 0;
	const add = (index: number) => {
		while (run < separators.length && separators[run].end <= index) run++;
		if (run === separators.length || index <= separators[run].start) candidates.push(index);
	};

	// Each printable Latin-1 character is a separate grapheme.
	if (/^[\x20-\x7e\xa0-\xff]+$/u.test(value)) {
		for (let index = 1; index < value.length; index++) add(index);
	} else {
		graphemeSegmenter ??= new Intl.Segmenter(undefined, { granularity: "grapheme" });
		for (const { index } of graphemeSegmenter.segment(value)) {
			if (index > 0) add(index);
		}
	}
	return candidates;
}

function inferredBoundaries(value: string, slotWeights: number[]): { boundaries: number[]; exact: boolean } | null {
	if (slotWeights.length <= 1) return { boundaries: [], exact: true };
	const runs: TextRegion[] = [];
	for (const match of value.matchAll(/[-\u2010-\u2015\s]+/g)) {
		runs.push({ start: match.index, end: match.index + match[0].length });
	}
	const separators = runs.filter((run) => run.start > 0 && run.end < value.length);
	if (separators.length === slotWeights.length - 1) {
		return { boundaries: separators.map((run) => run.end), exact: true };
	}

	const candidates = visibleGraphemeBoundaries(value, runs);
	if (candidates.length < slotWeights.length - 1) return null;
	const totalWeight = slotWeights.reduce((sum, weight) => sum + Math.max(1, weight), 0);
	let consumedWeight = 0;
	let next = 0;
	let run = 0;
	const boundaries: number[] = [];
	for (let index = 0; index < slotWeights.length - 1; index++) {
		if (next === candidates.length) return null;
		consumedWeight += Math.max(1, slotWeights[index]);
		const ideal = Math.round((consumedWeight / totalWeight) * value.length);
		const remaining = slotWeights.length - index - 2;
		// Leave a boundary per remaining slot. On ties, keep the earlier candidate.
		const last = candidates.length - remaining - 1;
		while (next < last && Math.abs(candidates[next + 1] - ideal) < Math.abs(candidates[next] - ideal)) next++;
		let selected = candidates[next++];
		while (run < separators.length && separators[run].end < selected) run++;
		if (run < separators.length && separators[run].start <= selected) {
			selected = separators[run].end;
			while (next < candidates.length && candidates[next] <= selected) next++;
		}
		boundaries.push(selected);
	}
	return { boundaries, exact: false };
}

function groupRegions(text: string, slotWeights: number[][]): { regions: TextRegion[]; exact: boolean } | null {
	const groupCount = slotWeights.length;
	if (groupCount === 1) return { regions: [{ start: 0, end: text.length }], exact: true };
	const wordSeparators = twoSpaceSeparatorRegions(text);
	if (wordSeparators.length === groupCount - 1) {
		const regions: TextRegion[] = [];
		let start = 0;
		for (const separator of wordSeparators) {
			regions.push({ start, end: separator.start });
			start = separator.end;
		}
		regions.push({ start, end: text.length });
		return { regions, exact: true };
	}

	const groupWeights = slotWeights.map((group) => group.reduce((sum, weight) => sum + weight, 0));
	const inferred = inferredBoundaries(text, groupWeights);
	if (!inferred || inferred.boundaries.length !== groupCount - 1) return null;
	const slices = splitTransliterationAtBoundaries(text, inferred.boundaries);
	const regions: TextRegion[] = [];
	let cursor = 0;
	for (const slice of slices) {
		const start = text.indexOf(slice.text, cursor);
		if (start < 0) return null;
		regions.push({ start, end: start + slice.text.length });
		cursor = start + slice.text.length + (slice.joinerAfter?.length ?? 0);
	}
	return { regions, exact: false };
}

function planTransliterationAlignment(
	words: WordTiming[],
	pieces: LanguagePieces | undefined,
	rawText: string,
	previousStatus?: TransliterationAlignmentStatus,
): TransliterationAlignmentPlan {
	const text = normalizeTransliterationForEditing(rawText);
	if (!text) {
		return { pieces: undefined, status: "inferred" };
	}
	if (words.length === 0) return { pieces, status: "inferred" };

	const existing = mappedTransliteration(words, pieces);
	if (existing !== null && normalizeTransliterationForEditing(existing) === text) {
		// Matching text preserves the mapping, but does not constitute manual review.
		return {
			pieces,
			status: previousStatus === "confirmed" || previousStatus === "needs-review" ? previousStatus : "inferred",
		};
	}
	if (previousStatus === "needs-review" && hasReadings(pieces)) return { pieces, status: "needs-review" };

	const slotWeights = timingLexicalWordGroups(words).map((group) => group.words.map((word) => [...word.text].length));
	const grouped = groupRegions(text, slotWeights);
	if (!grouped) {
		return {
			pieces,
			status: "unresolved",
			message: "This transliteration doesn't match the timed syllables.",
		};
	}

	const allBoundaries: number[] = [];
	let exact = grouped.exact;
	for (let groupIndex = 0; groupIndex < slotWeights.length; groupIndex++) {
		const { start, end } = grouped.regions[groupIndex];
		const local = inferredBoundaries(text.slice(start, end), slotWeights[groupIndex]);
		if (!local) {
			return {
				pieces,
				status: "unresolved",
				message: `Word ${groupIndex + 1} has more timed syllables than the transliteration has parts.`,
			};
		}
		exact &&= local.exact;
		for (const boundary of local.boundaries) allBoundaries.push(start + boundary);
		if (groupIndex < slotWeights.length - 1) allBoundaries.push(grouped.regions[groupIndex + 1].start);
	}

	const slices = splitTransliterationAtBoundaries(text, allBoundaries);
	if (slices.length !== words.length) {
		return { pieces, status: "unresolved", message: "Some syllables have no transliteration yet." };
	}
	return {
		pieces: slicedPieces(words, slices, pieces),
		status: exact ? "inferred" : "needs-review",
	};
}

function timedPrefixText(originalText: string, words: WordTiming[], text: string): string {
	const sourceCount = sourceWordCount(originalText);
	const timedCount = sourceWordCount(spacedText(words));
	if (timedCount >= sourceCount) return text;
	const groups = transliterationWordGroups(text);
	return groups.length === sourceCount ? groups.slice(0, timedCount).join("  ") : text;
}

function validateTransliterationAlignment(
	_originalText: string,
	transliteration: string,
	words?: WordTiming[],
	pieces?: LanguagePieces,
): string | null {
	if (!transliteration.trim() || !words?.length) return null;
	const plan = planTransliterationAlignment(words, pieces, transliteration);
	return plan.status === "unresolved" ? (plan.message ?? "Press Align to match this to the timing.") : null;
}

interface SideSource {
	text: string;
	words: WordTiming[] | undefined;
}

function sideSource(line: LyricLine, side: LanguageSide, splitChar: string): SideSource {
	return side === "main"
		? { text: lineText(line, splitChar), words: roleWords(line, "main") }
		: { text: backgroundText(line, splitChar) ?? "", words: roleWords(line, "bg") };
}

function sidePlan(
	line: LyricLine,
	side: LanguageSide,
	track: BackgroundLanguage | undefined,
	splitChar: string,
	status?: TransliterationAlignmentStatus,
): TransliterationAlignmentPlan | null {
	const { text, words } = sideSource(line, side, splitChar);
	if (!words?.length) return null;
	const pieces = trackPieces(line, side);
	return planTransliterationAlignment(
		words,
		pieces,
		timedPrefixText(text, words, track?.text ?? ""),
		status ?? track?.alignmentStatus,
	);
}

function withPlannedPieces(
	language: LineLanguage,
	side: LanguageSide,
	plan: TransliterationAlignmentPlan | null,
): LineLanguage {
	return plan ? withTrackPieces(language, side, plan.pieces) : language;
}

function withAlignedTransliteration(line: LyricLine, splitChar: string): LyricLine {
	const track = lineTransliteration(line);
	if (!track) return line;
	const main = withPlannedPieces(track, "main", sidePlan(line, "main", track.main, splitChar));
	const aligned = withPlannedPieces(main, "bg", sidePlan(line, "bg", track.bg, splitChar));
	return aligned === track ? line : { ...line, ...withLanguages(line, { transliteration: aligned }) };
}

function sameReading(a: BackgroundLanguage | undefined, b: BackgroundLanguage | undefined): boolean {
	return normalizeTransliterationForEditing(a?.text ?? "") === normalizeTransliterationForEditing(b?.text ?? "");
}

// Regeneration and text edits may build a fresh track object. When its reading
// is unchanged, retain the old mapping's review state rather than laundering
// an estimated mapping through the existing-fragments shortcut.
function sidePlanKeepingReview(
	line: LyricLine,
	sideTrack: BackgroundLanguage | undefined,
	side: LanguageSide,
	splitChar: string,
): TransliterationAlignmentPlan | null {
	const current = lineTransliteration(line)?.[side];
	const status = sideTrack?.alignmentStatus ?? (sameReading(current, sideTrack) ? current?.alignmentStatus : undefined);
	return sidePlan(line, side, sideTrack, splitChar, status);
}

function alignedSide<T extends BackgroundLanguage>(
	sideTrack: T,
	plan: TransliterationAlignmentPlan | null,
	alignmentStatus: TransliterationAlignmentStatus | undefined,
): T {
	return { ...withSidePieces(sideTrack, plan ? plan.pieces : sideTrack.pieces), alignmentStatus };
}

function alignTrackToLine(line: LyricLine, track: LineLanguage, splitChar: string): Pick<LyricLine, "languages"> {
	const mainPlan = sidePlanKeepingReview(line, track.main, "main", splitChar);
	const main = alignedSide(track.main, mainPlan, mainPlan?.status ?? "inferred");
	const bgPlan = sidePlanKeepingReview(line, track.bg, "bg", splitChar);
	const bg = track.bg && alignedSide(track.bg, bgPlan, track.bg.text ? (bgPlan?.status ?? "inferred") : undefined);
	const { bg: _bg, ...rest } = track;
	const { languages } = withLanguages(line, { transliteration: { ...rest, main, ...(bg && { bg }) } });
	const planned = mainPlan ? withPiecesOn(languages, "main", mainPlan.pieces) : languages;
	return { languages: bgPlan && !bg ? withPiecesOn(planned, "bg", bgPlan.pieces) : planned };
}

function withAlignedWords(line: LyricLine, splitChar: string): LyricLine {
	const track = lineTransliteration(line);
	return track ? { ...line, ...alignTrackToLine(line, track, splitChar) } : line;
}

export {
	alignTrackToLine,
	planTransliterationAlignment,
	timedPrefixText,
	validateTransliterationAlignment,
	withAlignedTransliteration,
	withAlignedWords,
};
