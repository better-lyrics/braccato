import type { LinkGroup } from "./group";
import { attachedByInstance, firstTimedIn, offsetBetweenInstanceLines, sharesTiming } from "./group-shared-timing";
import { isSlotLine } from "./instance-predicates";
import type { LyricLine } from "./line";

// -- Types --------------------------------------------------------------------

// A line that gives one slot to a template, and how far it moves to sit in the picked instance's time; null when no
// shared timed slot places it, so the slot goes in untimed.
interface SlotSource {
	line: LyricLine;
	slot: number;
	shift: number | null;
}

// -- Functions ----------------------------------------------------------------

function templateSourceInstance(
	lines: readonly LyricLine[],
	group: LinkGroup | undefined,
	fallback: number,
	splitChar: string,
): number {
	if (!group?.sharesTiming) return fallback;
	const instances = attachedByInstance(lines, group.id);
	const shared = [...instances.keys()].filter((idx) => sharesTiming(group, idx));
	return firstTimedIn(instances, shared, splitChar) ?? shared[0] ?? fallback;
}

function pickedTemplateSource(
	lines: readonly LyricLine[],
	group: LinkGroup | undefined,
	picked: number,
	splitChar: string,
): number {
	if (!group?.sharesTiming || sharesTiming(group, picked)) return picked;
	return templateSourceInstance(lines, group, picked, splitChar);
}

// Every slot of the group from the picked instance's attached lines. A slot it lost (detached or missing) comes from
// an instance holding every slot, else from any instance holding that one, moved into the picked instance's time; an
// instance that shares a timed slot with the pick comes first, as only it can be moved there.
function templateSlotSources(lines: readonly LyricLine[], groupId: string, picked: number): SlotSource[] {
	const byInstance = new Map<number, Map<number, LyricLine>>();
	const all = new Set<number>();
	for (const line of lines) {
		if (!isSlotLine(line) || line.groupId !== groupId) continue;
		const held = byInstance.get(line.instanceIdx) ?? new Map<number, LyricLine>();
		if (!held.has(line.templateLineIdx)) held.set(line.templateLineIdx, line);
		byInstance.set(line.instanceIdx, held);
		all.add(line.templateLineIdx);
	}
	const slots = [...all].sort((a, b) => a - b);
	const own = byInstance.get(picked);
	const complete = (idx: number) => byInstance.get(idx)?.size === slots.length;
	const instances = [...byInstance.keys()].sort((a, b) => a - b);
	const donors = [...instances.filter(complete), ...instances.filter((idx) => !complete(idx))];
	const offsets = new Map<number, number | null>();
	let attached: Map<number, LyricLine[]> | undefined;
	return slots.flatMap((slot) => {
		const local = own?.get(slot);
		if (local) return [{ line: local, slot, shift: 0 }];
		let first: SlotSource | undefined;
		for (const idx of donors) {
			const line = byInstance.get(idx)?.get(slot);
			if (!line) continue;
			if (!offsets.has(idx)) {
				attached ??= attachedByInstance(lines, groupId);
				offsets.set(idx, offsetBetweenInstanceLines(attached.get(idx) ?? [], attached.get(picked) ?? []));
			}
			const shift = offsets.get(idx) ?? null;
			if (shift !== null) return [{ line, slot, shift }];
			first ??= { line, slot, shift };
		}
		return first ? [first] : [];
	});
}

// -- Exports ------------------------------------------------------------------

export { pickedTemplateSource, templateSlotSources, templateSourceInstance };
