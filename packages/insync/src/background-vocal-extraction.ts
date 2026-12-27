import { type BracketJoin, joinBackgroundText } from "./background-vocal-brackets";
import { gluedGroups } from "./background-vocal-glued-groups";
import { withOnePairBackground } from "./background-vocal-one-pair";
import { mergeStandaloneInto } from "./background-vocal-standalone-merge";
import { withTimedBackgroundJoined } from "./background-vocal-timed-join";
import { extractInlineWordSynced, groupsText } from "./background-vocal-word-synced";
import { isLinked, isSlotLine } from "./instance-predicates";
import type { LineUpdate, LyricLine } from "./line";
import { keepsBackgroundTiming, withBackground, withSeededBackground } from "./line-background";
import { bgBounds } from "./line-bounds";
import { isWordSynced } from "./line-predicates";
import { backgroundText, lineText } from "./line-text";
import { backgroundTrack, mainTrack } from "./line-track";
import { withMainTrack, withTrackText } from "./line-track-writes";

// -- Types --------------------------------------------------------------------

interface ParenGroup {
	inner: string;
	start: number;
	end: number;
}

type ParenScanStatus = "balanced" | "unbalanced" | "nested";

interface ParenScan {
	status: ParenScanStatus;
	groups: ParenGroup[];
}

type LineClassKind = "none" | "inline" | "standalone" | "skip";

interface LineClassification {
	kind: LineClassKind;
	groups: ParenGroup[];
	bgText: string;
	mainText: string;
}

interface ExtractOptions extends BracketJoin {
	mergeStandaloneLines: boolean;
}

// -- Scanner ------------------------------------------------------------------

function scanParenGroups(text: string): ParenScan {
	const groups: ParenGroup[] = [];
	if (!text.includes("(")) return { status: text.includes(")") ? "unbalanced" : "balanced", groups };
	let openIndex = -1;
	for (let i = 0; i < text.length; i++) {
		if (text[i] === "(") {
			if (openIndex !== -1) return { status: "nested", groups: [] };
			openIndex = i;
		} else if (text[i] === ")") {
			if (openIndex === -1) return { status: "unbalanced", groups: [] };
			groups.push({ inner: text.slice(openIndex + 1, i), start: openIndex, end: i });
			openIndex = -1;
		}
	}
	if (openIndex !== -1) return { status: "unbalanced", groups: [] };
	return { status: "balanced", groups };
}

// -- Classification -----------------------------------------------------------

function classifyGroups(text: string, groups: ParenGroup[]): LineClassification {
	const bgText = groups.length ? groupsText(groups, "space") : "";
	if (!bgText) return { kind: "none", groups, bgText, mainText: text };
	let rest = "";
	let from = 0;
	for (const group of groups) {
		rest += text.slice(from, group.start);
		from = group.end + 1;
	}
	const mainText = (rest + text.slice(from)).replace(/ {2,}/g, " ").trim();
	return { kind: mainText.length === 0 ? "standalone" : "inline", groups, bgText, mainText };
}

function classifyLine(text: string): LineClassification {
	const scan = scanParenGroups(text);
	if (scan.status !== "balanced") return { kind: "skip", groups: [], bgText: "", mainText: text };
	return classifyGroups(text, scan.groups);
}

// -- Extraction ---------------------------------------------------------------

// A background timed by hand keeps typed brackets beside it as text; a seeded one is seeded again with them, as a paste.
function backgroundRefuses(line: LyricLine): boolean {
	return bgBounds(line) !== null && backgroundTrack(line)?.source !== "extraction";
}

function extractInline(
	line: LyricLine,
	classified: LineClassification,
	options: ExtractOptions,
	splitChar: string,
	songEnd = Number.POSITIVE_INFINITY,
): LyricLine {
	if (classified.kind !== "inline" || backgroundRefuses(line)) return line;
	if (isWordSynced(line)) return extractInlineWordSynced(line, classified, options, splitChar, songEnd);
	const base = backgroundText(line, splitChar);
	const fromExtraction = backgroundTrack(line)?.source === "extraction";
	const withMain = withMainTrack(line, withTrackText(mainTrack(line), classified.mainText, splitChar));
	const joined = joinBackgroundText(base, groupsText(classified.groups, options.separator), options);
	if (keepsBackgroundTiming(line, splitChar, songEnd))
		return withTimedBackgroundJoined(withMain, joined, options, splitChar);
	return withBackground(
		withMain,
		{ text: joined, source: base && !fromExtraction ? "manual" : "extraction" },
		splitChar,
	);
}

function extractInlineFromLine(
	line: LyricLine,
	options: ExtractOptions,
	splitChar: string,
	songEnd = Number.POSITIVE_INFINITY,
): LyricLine {
	const extracted = extractInline(line, classifyLine(lineText(line, splitChar)), options, splitChar, songEnd);
	return extracted === line ? line : withSeededBackground(extracted, splitChar, songEnd);
}

// Other instances of a group line take the extraction from its template.
function extractInlineOnLine(
	lines: LyricLine[],
	lineId: string,
	options: ExtractOptions,
	splitChar: string,
	songEnd = Number.POSITIVE_INFINITY,
): LineUpdate[] {
	const target = lines.find((line) => line.id === lineId);
	if (!target) return [];
	const extracted = extractInlineFromLine(target, options, splitChar, songEnd);
	return extracted === target ? [] : [{ id: lineId, updates: { tracks: extracted.tracks } }];
}

// -- Linked instances ---------------------------------------------------------

// Linked instances of one template line show one text, so extraction changes all of them or none.
function extractionSlot(line: LyricLine): string | null {
	return isSlotLine(line) ? `${line.groupId}\u0000${line.templateLineIdx}` : null;
}

// A linked line with inline brackets that extraction leaves as it is keeps every instance of its template line.
function refusesExtraction(line: LyricLine, options: ExtractOptions, splitChar: string): boolean {
	if (!isSlotLine(line)) return false;
	const classified = classifyLine(lineText(line, splitChar));
	return classified.kind === "inline" && extractInline(line, classified, options, splitChar) === line;
}

function keepsTypedBackgroundGroups(line: LyricLine, splitChar: string): boolean {
	return backgroundRefuses(line) && lineHasInlineParens(line, splitChar);
}

// Group indices a timed copy keeps as text because one of its words reaches into them, by slot.
function slotKeptGroups(lines: readonly LyricLine[], splitChar: string): Map<string, Set<number>> {
	const kept = new Map<string, Set<number>>();
	for (const line of lines) {
		const slot = extractionSlot(line);
		if (slot === null || !isWordSynced(line)) continue;
		const { groups } = scanParenGroups(lineText(line, splitChar));
		if (!groups.length) continue;
		const glued = gluedGroups(line, groups, splitChar);
		if (glued.size === 0) continue;
		const slotKept = kept.get(slot) ?? new Set<number>();
		for (const [index, group] of groups.entries()) if (glued.has(group)) slotKept.add(index);
		kept.set(slot, slotKept);
	}
	return kept;
}

// -- Whole-list transform -----------------------------------------------------

// Brackets in the lyrics move to the background; backgrounds stay as they were typed.
function extractBracketGroups(
	lines: LyricLine[],
	options: ExtractOptions,
	splitChar: string,
	songEnd = Number.POSITIVE_INFINITY,
): LyricLine[] {
	return extractLines(lines, options, splitChar, songEnd, false);
}

function extractLines(
	lines: LyricLine[],
	options: ExtractOptions,
	splitChar: string,
	songEnd: number,
	onePair: boolean,
): LyricLine[] {
	const result: LyricLine[] = [];
	// Changed rows need seeding. Keep their originals in case a linked copy refuses extraction.
	const originals = new Map<number, LyricLine>();
	const refusedSlots = new Set<string>();
	const keptBySlot = slotKeptGroups(lines, splitChar);
	for (const line of lines) {
		const text = lineText(line, splitChar);
		const classified = classifyLine(text);
		if (classified.kind === "inline") {
			const slot = extractionSlot(line);
			// Every linked copy keeps the groups any one of them keeps.
			const kept = keptBySlot.get(slot ?? "");
			const selected = kept
				? classifyGroups(
						text,
						classified.groups.filter((_, i) => !kept.has(i)),
					)
				: classified;
			const extracted = extractInline(line, selected, options, splitChar, songEnd);
			if (extracted !== line) originals.set(result.length, line);
			else if (slot !== null) refusedSlots.add(slot);
			result.push(extracted);
			continue;
		}
		if (classified.kind === "standalone" && options.mergeStandaloneLines) {
			const prevIndex = result.length - 1;
			const prev = result[prevIndex];
			if (
				prev &&
				lineText(prev, splitChar).trim().length > 0 &&
				classifyLine(lineText(prev, splitChar)).kind === "none" &&
				!isLinked(prev) &&
				!isLinked(line)
			) {
				const merged = mergeStandaloneInto(
					prev,
					line,
					groupsText(classified.groups, options.separator),
					originals.has(prevIndex),
					options,
					splitChar,
					songEnd,
				);
				if (merged) {
					result[prevIndex] = merged;
					originals.set(prevIndex, prev);
					continue;
				}
			}
		}
		result.push(line);
	}
	// Linked instances of one template line show one text, so one instance that cannot be extracted keeps them all.
	for (let index = 0; index < result.length; index++) {
		const line = result[index];
		const original = originals.get(index);
		if (refusedSlots.size && refusedSlots.has(extractionSlot(line) ?? "")) {
			result[index] = original ?? line;
			continue;
		}
		const seeded = original ? withSeededBackground(line, splitChar, songEnd) : line;
		result[index] = onePair ? withOnePairBackground(seeded, options, splitChar) : seeded;
	}
	return result;
}

// Brackets move to the background, and every background becomes one pair.
function extractBackgroundVocals(
	lines: LyricLine[],
	options: ExtractOptions,
	splitChar: string,
	songEnd = Number.POSITIVE_INFINITY,
): LyricLine[] {
	return extractLines(lines, options, splitChar, songEnd, true);
}

function lineHasInlineParens(line: LyricLine, splitChar: string): boolean {
	return classifyLine(lineText(line, splitChar)).kind === "inline";
}

// -- Exports ------------------------------------------------------------------

export type { ExtractOptions, LineClassification, ParenGroup };
export {
	classifyLine,
	extractBackgroundVocals,
	extractBracketGroups,
	extractInlineFromLine,
	extractInlineOnLine,
	extractionSlot,
	keepsTypedBackgroundGroups,
	lineHasInlineParens,
	refusesExtraction,
	scanParenGroups,
};
