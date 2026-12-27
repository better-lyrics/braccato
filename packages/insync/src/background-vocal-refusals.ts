import { classifyLine, extractionSlot, keepsTypedBackgroundGroups } from "./background-vocal-extraction";
import { gluedGroups } from "./background-vocal-glued-groups";
import type { LyricLine } from "./line";
import { isWordSynced } from "./line-predicates";
import { lineText } from "./line-text";
import { memoBySplitCharacter } from "./memo-by-identity";

// -- Types --------------------------------------------------------------------

type BackgroundBracketRefusal = "own" | "linked" | "glued";

// -- Helpers ------------------------------------------------------------------

const lineBrackets = memoBySplitCharacter((line: LyricLine, splitChar: string) => {
	const { kind, groups } = classifyLine(lineText(line, splitChar));
	if (kind !== "inline") return null;
	if (keepsTypedBackgroundGroups(line, splitChar)) return "own";
	return isWordSynced(line) && gluedGroups(line, groups, splitChar).size ? "glued" : "inline";
});

// -- Functions ----------------------------------------------------------------

// Lines whose typed brackets stay text because of a timed background: their own, or a linked instance's, which
// refuses extraction for every instance of its template line; or because a timed word holds the bracket.
function backgroundBracketRefusals(
	lines: readonly LyricLine[],
	splitChar: string,
): Map<string, BackgroundBracketRefusal> {
	const refusals = new Map<string, BackgroundBracketRefusal>();
	const refusedSlots = new Set<string>();
	const glued: string[] = [];
	for (const line of lines) {
		const reason = lineBrackets(line, splitChar);
		if (reason === "glued") glued.push(line.id);
		if (reason !== "own") continue;
		refusals.set(line.id, "own");
		const slot = extractionSlot(line);
		if (slot !== null) refusedSlots.add(slot);
	}
	// Keep the refusal order and priority even if two rows share an id.
	for (const id of glued) if (!refusals.has(id)) refusals.set(id, "glued");
	if (refusedSlots.size === 0) return refusals;
	for (const line of lines) {
		const slot = extractionSlot(line);
		if (slot === null || !refusedSlots.has(slot) || refusals.has(line.id)) continue;
		if (lineBrackets(line, splitChar) !== null) refusals.set(line.id, "linked");
	}
	return refusals;
}

// -- Exports ------------------------------------------------------------------

export type { BackgroundBracketRefusal };
export { backgroundBracketRefusals };
