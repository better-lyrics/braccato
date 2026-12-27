import { wouldDropCrossInstance } from "./cross-instance";
import { type SlotLine, isLinked, isSlotLine } from "./instance-predicates";
import type { LyricLine } from "./line";

// -- Functions ----------------------------------------------------------------

// An instance takes a move between two of its template lines only whole, so where another instance follows the
// template at just one of the two lines, that line becomes its instance's own instead of diverging from the template.
function addUnpairedLines(lines: readonly LyricLine[], pairs: readonly SlotLine[][], leaving: Set<string>) {
	if (!pairs.length) return;
	const groups = new Map<string, Map<number, Map<number, SlotLine>>>();
	for (const [source] of pairs) groups.set(source.groupId, new Map());
	for (const line of lines) {
		if (!isLinked(line)) continue;
		const instances = groups.get(line.groupId);
		if (!instances) continue;
		let slots = instances.get(line.instanceIdx);
		if (!slots) {
			slots = new Map();
			instances.set(line.instanceIdx, slots);
		}
		if (isSlotLine(line)) slots.set(line.templateLineIdx, line);
	}
	for (const [source, target] of pairs) {
		for (const slots of groups.get(source.groupId)?.values() ?? []) {
			const from = slots.get(source.templateLineIdx);
			const to = slots.get(target.templateLineIdx);
			if (from && !to) leaving.add(from.id);
			if (to && !from) leaving.add(to.id);
		}
	}
}

// Text moved between a group line and a line of any other instance, or of none, or a detached one, makes that group
// line its instance's own; text moved inside one instance changes its template.
function linesLeavingTheirTemplate(
	lines: readonly LyricLine[],
	moves: readonly { sourceLineId: string; targetLineId: string }[],
	linesById: Map<string, LyricLine>,
): Set<string> {
	const leaving = new Set<string>();
	const pairs: SlotLine[][] = [];
	let previous: (typeof moves)[number] | undefined;
	for (const move of moves) {
		// Consecutive words between the same two lines all detach the same slots.
		if (move.sourceLineId === previous?.sourceLineId && move.targetLineId === previous.targetLineId) continue;
		previous = move;
		const source = linesById.get(move.sourceLineId);
		const target = linesById.get(move.targetLineId);
		if (!source || !target || source.id === target.id) continue;
		if (!wouldDropCrossInstance(source, target) && !source.detached === !target.detached) {
			if (isSlotLine(source) && isSlotLine(target)) pairs.push([source, target]);
			continue;
		}
		for (const line of [source, target]) if (isLinked(line) && !line.detached) leaving.add(line.id);
	}
	addUnpairedLines(lines, pairs, leaving);
	return leaving;
}

// -- Exports ------------------------------------------------------------------

export { linesLeavingTheirTemplate };
