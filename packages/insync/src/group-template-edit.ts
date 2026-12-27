import type { LinkGroup } from "./group";
import { carriedLine, sameSharedContent } from "./group-carried-line";
import { sharesTiming } from "./group-shared-timing";
import type { LineageCounterpart, LineagePair } from "./group-syllable-lineage";
import type { InstanceAnchors } from "./group-template-copy";
import { instanceBounds } from "./instance-bounds";
import { instanceKey } from "./instance-key";
import { type LinkedLine, type SlotLine, isLinked, isSlotLine } from "./instance-predicates";
import type { LyricLine } from "./line";
import { nextLineStart, previousLineEnd } from "./line-neighbour-bounds";
import { lineLookup } from "./selection-resolve";

// -- Types --------------------------------------------------------------------

interface TemplateEditInput {
	before: readonly LyricLine[];
	after: LyricLine[];
	groups: readonly LinkGroup[];
	// Where each instance sits, from the doc; read from the lines when left out.
	anchors?: InstanceAnchors;
	splitChar: string;
	// Where the song ends; unbounded when not given.
	songEnd?: number;
}

// A split that reached other instances, with how many instances have it now.
interface CarriedSplit {
	groupId: string;
	instances: number;
}

interface TemplateEdits {
	lines: LyricLine[];
	splits: CarriedSplit[];
	// Group lines the command edited to other content than their template line's edit, made their instance's own.
	detachedIds: string[];
}

interface Edit {
	before: LyricLine;
	after: LinkedLine;
}

// -- Constants ----------------------------------------------------------------

const DETACHED_SLOT = -1;

// -- Helpers ------------------------------------------------------------------

const slotKey = (groupId: string, slot: number) => `${groupId}\u0000${slot}`;

// Group lines whose shared content changed, first of each template line in song order. Keep detached edits too
// so a word moved to or from a detached line stays on this instance.
function templateLineEdits(before: readonly LyricLine[], after: readonly LyricLine[]) {
	const byId = lineLookup(before);
	const bySlot = new Map<string, Edit>();
	const edited = new Set<string>();
	const groupIds = new Set<string>();
	const detached: Edit[] = [];
	for (let index = 0; index < after.length; index++) {
		const line = after[index];
		if (before[index] === line || !isLinked(line)) continue;
		const previous = before[index]?.id === line.id ? before[index] : byId(line.id);
		if (!previous || previous === line) continue;
		if (!isSlotLine(line)) {
			detached.push({ before: previous, after: line });
			continue;
		}
		if (!isSlotLine(previous) || previous.groupId !== line.groupId || previous.templateLineIdx !== line.templateLineIdx)
			continue;
		if (sameSharedContent(previous, line)) continue;
		edited.add(line.id);
		groupIds.add(line.groupId);
		const key = slotKey(line.groupId, line.templateLineIdx);
		if (!bySlot.has(key)) bySlot.set(key, { before: previous, after: line });
	}
	return { bySlot, edited, groupIds, detached };
}

// The lines of every instance of the edited groups by template line, read in one pass.
function linesByInstance(
	lines: readonly LyricLine[],
	groupIds: ReadonlySet<string>,
): Map<string, Map<number, SlotLine>> {
	const byInstance = new Map<string, Map<number, SlotLine>>();
	for (const line of lines) {
		if (!isSlotLine(line) || !groupIds.has(line.groupId)) continue;
		const key = instanceKey(line.groupId, line.instanceIdx);
		const bySlot = byInstance.get(key) ?? new Map<number, SlotLine>();
		bySlot.set(line.templateLineIdx, line);
		byInstance.set(key, bySlot);
	}
	return byInstance;
}

// The other instance's syllable where each syllable of the edited instance stood, on any of its lines, so a word
// moved from one line to another keeps that instance's timing.
function counterpartOf(source?: Map<number, SlotLine>, target?: Map<number, SlotLine>): LineageCounterpart {
	if (!source || !target) return () => undefined;
	const pairs = new Map<string, LineagePair>();
	for (const [slot, line] of source) {
		const other = target.get(slot);
		if (!other) continue;
		line.tracks.forEach((track, index) => {
			const otherTrack = other.tracks[index];
			if (!otherTrack || otherTrack.role !== track.role || otherTrack.syllables.length !== track.syllables.length)
				return;
			track.syllables.forEach((syllable, position) => {
				pairs.set(syllable.id, { source: syllable, target: otherTrack.syllables[position] });
			});
		});
	}
	return (id) => pairs.get(id);
}

// Template lines a command moved syllables between, by the slots of each: an instance takes such a move only whole. A
// detached line of the group stands for a slot no instance holds, so a move to or from one reaches no other instance.
// Syllable ids are matched within one instance, since instances on the template's ids share them.
function slotsMovedTogether(moved: Edit[]): Map<string, Set<number>> {
	const together = new Map<string, Set<number>>();
	if (moved.length < 2) return together;
	const slotOf = (line: LinkedLine) => (isSlotLine(line) ? line.templateLineIdx : DETACHED_SLOT);
	const origins = new Map<string, Map<string, number>>();
	for (const { before, after } of moved) {
		const key = instanceKey(after.groupId, after.instanceIdx);
		const slots = origins.get(key) ?? new Map<string, number>();
		const slot = slotOf(after);
		for (const track of before.tracks) for (const { id } of track.syllables) slots.set(id, slot);
		origins.set(key, slots);
	}
	const link = (groupId: string, from: number, to: number) => {
		const key = slotKey(groupId, from);
		together.set(key, (together.get(key) ?? new Set([from])).add(to));
	};
	for (const { after } of moved) {
		const slot = slotOf(after);
		const slots = origins.get(instanceKey(after.groupId, after.instanceIdx));
		for (const track of after.tracks)
			for (const { id } of track.syllables) {
				const from = slots?.get(id);
				if (from === undefined || from === slot) continue;
				link(after.groupId, from, slot);
				link(after.groupId, slot, from);
			}
	}
	return together;
}

function isSplit(edit: Edit): boolean {
	return edit.after.tracks.some((track, index) => {
		const previous = edit.before.tracks[index];
		if (!previous || track.syllables.length <= previous.syllables.length) return false;
		const text = (syllables: typeof track.syllables) => syllables.map((syllable) => syllable.text).join("");
		return text(track.syllables) === text(previous.syllables);
	});
}

// -- Functions ----------------------------------------------------------------

// An edit to a group line's content is an edit to its template line, so every other instance that follows the
// template and was not edited itself gets it: on the shared timing where both instances share it, else on its own
// timing. Detached lines keep their own content, and so does an instance missing a line the command moved words to or
// from. An instance the same command edited differently keeps its edit as its own line. Work grows with the lines and
// the edited template lines.
function carryTemplateEdits({
	before,
	after,
	groups,
	anchors,
	splitChar,
	songEnd = Number.POSITIVE_INFINITY,
}: TemplateEditInput): TemplateEdits {
	const { bySlot, edited, groupIds, detached } = templateLineEdits(before, after);
	if (!bySlot.size) return { lines: after, splits: [], detachedIds: [] };
	const groupsById = new Map(groups.map((group) => [group.id, group]));
	const byInstance = linesByInstance(before, groupIds);
	// Without the doc's anchors, an instance anchors at its first time.
	const starts = new Map<string, number | undefined>();
	const anchor = (groupId: string, idx: number) => {
		if (anchors) return anchors(groupId).get(idx);
		const key = instanceKey(groupId, idx);
		if (!starts.has(key)) starts.set(key, instanceBounds([...(byInstance.get(key)?.values() ?? [])])?.begin);
		return starts.get(key);
	};
	const counterparts = new Map<string, LineageCounterpart>();
	const counterpartFor = (groupId: string, from: number, to: number) => {
		const source = instanceKey(groupId, from);
		const key = `${source}\u0000${to}`;
		const known = counterparts.get(key);
		if (known) return known;
		const counterpart = counterpartOf(byInstance.get(source), byInstance.get(instanceKey(groupId, to)));
		counterparts.set(key, counterpart);
		return counterpart;
	};
	const movedTogether = slotsMovedTogether([...bySlot.values(), ...detached]);
	const splits = new Map<string, Set<number>>();
	const detachedIds: string[] = [];
	let lines = after;
	after.forEach((line, index) => {
		if (!isSlotLine(line) || !groupIds.has(line.groupId)) return;
		const key = slotKey(line.groupId, line.templateLineIdx);
		const edit = bySlot.get(key);
		if (!edit || sameSharedContent(line, edit.after)) return;
		if (edited.has(line.id)) {
			if (lines === after) lines = [...after];
			lines[index] = { ...line, detached: true };
			detachedIds.push(line.id);
			return;
		}
		for (const slot of movedTogether.get(key) ?? []) {
			const other = byInstance.get(instanceKey(line.groupId, line.instanceIdx))?.get(slot);
			if (!other || edited.has(other.id)) return;
		}
		const { groupId, instanceIdx: from } = edit.after;
		const group = groupsById.get(groupId);
		const shared = sharesTiming(group, from) && sharesTiming(group, line.instanceIdx);
		const sourceAt = shared ? anchor(groupId, from) : undefined;
		const targetAt = shared ? anchor(groupId, line.instanceIdx) : undefined;
		const carried = carriedLine({
			before: edit.before,
			after: edit.after,
			own: line,
			offset: sourceAt === undefined || targetAt === undefined ? null : targetAt - sourceAt,
			counterpart: counterpartFor(groupId, from, line.instanceIdx),
			// Only newly timed syllables need to search across adjacent untimed lines.
			room: {
				get floor() {
					return previousLineEnd(after, index);
				},
				get limit() {
					return nextLineStart(after, index);
				},
			},
			splitChar,
			songEnd,
		});
		if (lines === after) lines = [...after];
		lines[index] = carried;
		if (isSplit(edit)) splits.set(groupId, (splits.get(groupId) ?? new Set([from])).add(line.instanceIdx));
	});
	return {
		lines,
		splits: [...splits].map(([groupId, instances]) => ({ groupId, instances: instances.size })),
		detachedIds,
	};
}

// -- Exports ------------------------------------------------------------------

export type { CarriedSplit };
export { carryTemplateEdits };
