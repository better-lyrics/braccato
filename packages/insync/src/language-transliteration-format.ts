import type { WordTiming } from "./word-timing";

const DASHES = /[-\u2010-\u2015]+/g;

interface TimingWordGroup {
	words: WordTiming[];
	startIndex: number;
}

interface TransliterationSlice {
	text: string;
	joinerAfter?: string;
}

/** Display literal separator dashes with the preceding slot's timing, without changing stored mappings. */
function timedTransliterationSlice({ text, joinerAfter = "" }: TransliterationSlice): TransliterationSlice {
	const timedJoiner = /[-\u2010-\u2015]/.test(joinerAfter) ? joinerAfter.trimEnd() : "";
	return { text: text + timedJoiner, joinerAfter: joinerAfter.slice(timedJoiner.length) };
}

interface SeparatorRegion {
	start: number;
	end: number;
}

/** Preserve Composer's visible one-space/two-space reading convention. */
function normalizeTransliterationForEditing(value: string): string {
	return value
		.replace(/[^\S ]/g, " ")
		.replace(/ {3,}/g, "  ")
		.trim();
}

/** Double spaces delimit romanized words; single spaces remain inside them. */
function transliterationWordGroups(value: string): string[] {
	const normalized = normalizeTransliterationForEditing(value);
	return normalized ? normalized.split(/ {2}/) : [];
}

function twoSpaceSeparatorRegions(value: string): SeparatorRegion[] {
	const regions: SeparatorRegion[] = [];
	for (let start = value.indexOf("  "); start !== -1; start = value.indexOf("  ", start + 2)) {
		regions.push({ start, end: start + 2 });
	}
	return regions;
}

/** Visible pronunciation units. These are hints, never timing boundaries. */
function transliterationPronunciationParts(value: string): string[] {
	const normalized = normalizeTransliterationForEditing(value);
	return normalized ? normalized.split(/ +/) : [];
}

/** Source spaces are the canonical lexical boundaries, independent of group IDs. */
function timingLexicalWordGroups(words: WordTiming[]): TimingWordGroup[] {
	const result: TimingWordGroup[] = [];
	let startIndex = 0;
	for (let index = 0; index < words.length; index++) {
		if (!words[index].sep.endsWith(" ") && index < words.length - 1) continue;
		result.push({ words: words.slice(startIndex, index + 1), startIndex });
		startIndex = index + 1;
	}
	return result;
}

function sourceWordCount(originalText: string): number {
	return originalText.match(/\S+/g)?.length ?? 0;
}

function leadingUntimedSeparator(value: string): string {
	return value.match(/^[-\u2010-\u2015\s]+/)?.[0] ?? "";
}

function trailingUntimedSeparator(value: string): string {
	let start = value.length;
	while (start > 0 && /[-\u2010-\u2015\s]/.test(value[start - 1])) start--;
	return value.slice(start);
}

function withoutEdgeUntimedSeparators(value: string): string {
	const leading = leadingUntimedSeparator(value);
	const trailing = trailingUntimedSeparator(value.slice(leading.length));
	return value.slice(leading.length, value.length - trailing.length);
}

/**
 * Split visible reading text without consuming spaces or punctuation as timing
 * slots. A separator adjacent to a boundary is restored as its exact joiner.
 */
function splitTransliterationAtBoundaries(
	value: string,
	boundaries: number[],
	{ preserveEdgeDashes = false }: { preserveEdgeDashes?: boolean } = {},
): TransliterationSlice[] {
	const points = boundaries.toSorted((a, b) => a - b);
	const slices: TransliterationSlice[] = [];
	let start = 0;
	for (let index = 0; index <= points.length; index++) {
		const last = index === points.length;
		const point = last ? value.length : points[index];
		if (point < start || point > value.length) continue;
		const part = value.slice(start, point);
		start = point;
		const first = slices.length === 0;
		const leading = leadingUntimedSeparator(part);
		const trailing = trailingUntimedSeparator(part);
		// The alignment editor keeps visible edge dashes, including a reading consisting only of dashes.
		const prefix = preserveEdgeDashes && first ? leading.trimStart() : "";
		const suffix = preserveEdgeDashes && last && !(first && leading.length === part.length) ? trailing.trimEnd() : "";
		const text = prefix + part.slice(leading.length, part.length - trailing.length) + suffix;
		if (!first && leading) slices[slices.length - 1].joinerAfter += leading;
		slices.push(last ? { text } : { text, joinerAfter: trailing });
	}
	return slices;
}

function hasLexicalBoundaryAfter(words: readonly Pick<WordTiming, "sep">[], index: number): boolean {
	return index < words.length - 1 && words[index].sep.endsWith(" ");
}

export {
	DASHES,
	hasLexicalBoundaryAfter,
	leadingUntimedSeparator,
	normalizeTransliterationForEditing,
	sourceWordCount,
	splitTransliterationAtBoundaries,
	timedTransliterationSlice,
	timingLexicalWordGroups,
	trailingUntimedSeparator,
	transliterationPronunciationParts,
	transliterationWordGroups,
	twoSpaceSeparatorRegions,
	withoutEdgeUntimedSeparators,
};
export type { TransliterationSlice };
