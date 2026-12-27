import type { LinkGroup } from "./group";
import { instanceBounds } from "./instance-bounds";
import { instanceKey } from "./instance-key";
import { isAttachedToInstance, isLinked } from "./instance-predicates";
import type { LyricLine } from "./line";
import { bgBounds, mainBounds } from "./line-bounds";
import { isWordSynced } from "./line-predicates";
import { isLineFullyTimed, isSyncableLine } from "./line-sync-progress";
import { roleWords } from "./line-track";
import { songEndOrUnbounded } from "./song-end";
import { isStructurallyEqual } from "./structural-equal";
import { withoutWordIds } from "./word-id";

// -- Types --------------------------------------------------------------------

interface TimeRange {
	min: number;
	max: number;
}

// -- Constants ----------------------------------------------------------------

const UNBOUNDED_TIME_RANGE: TimeRange = { min: 0, max: Number.POSITIVE_INFINITY };

// -- Predicates ---------------------------------------------------------------

function sharesTiming(group: LinkGroup | undefined, instanceIdx: number | undefined): boolean {
	if (!group?.sharesTiming || instanceIdx === undefined) return false;
	return !group.ownTimingInstances?.includes(instanceIdx);
}

function keepsOwnTiming(group: LinkGroup, instanceIdx: number): boolean {
	return group.sharesTiming === true && !sharesTiming(group, instanceIdx);
}

function isSharedLine(line: LyricLine, groupsById: ReadonlyMap<string, LinkGroup>): boolean {
	return isLinked(line) && !line.detached && sharesTiming(groupsById.get(line.groupId), line.instanceIdx);
}

// -- Instances ----------------------------------------------------------------

// Keep detached lines here too. They count toward the instance numbers shown in timing suggestions.
function linesByGroup(lines: readonly LyricLine[]): Map<string, LyricLine[]> {
	const groups = new Map<string, LyricLine[]>();
	for (const line of lines) {
		if (!isLinked(line)) continue;
		const group = groups.get(line.groupId);
		if (group) group.push(line);
		else groups.set(line.groupId, [line]);
	}
	return groups;
}

// Build once for each edit. Callers can reorder, replace or detach rows between edits.
function attachedByInstance(lines: readonly LyricLine[], groupId: string): Map<number, LyricLine[]> {
	const instances = new Map<number, LyricLine[]>();
	for (const line of lines) {
		if (!isLinked(line) || line.groupId !== groupId || line.detached) continue;
		const attached = instances.get(line.instanceIdx);
		if (attached) attached.push(line);
		else instances.set(line.instanceIdx, [line]);
	}
	// A Set counts a malformed NaN index in song order, but strict instance matching attaches no lines to it.
	if (instances.has(Number.NaN)) instances.set(Number.NaN, []);
	return instances;
}

function instancesInLineOrder(lines: readonly LyricLine[], groupId: string): number[] {
	return [...attachedByInstance(lines, groupId).keys()];
}

function sharedInstancesInLineOrder(lines: readonly LyricLine[], group: LinkGroup): number[] {
	return instancesInLineOrder(lines, group.id).filter((instanceIdx) => sharesTiming(group, instanceIdx));
}

function attachedLinesOfInstance(lines: readonly LyricLine[], groupId: string, instanceIdx: number): LyricLine[] {
	return lines.filter((line) => isAttachedToInstance(line, groupId, instanceIdx));
}

function instanceStart(lines: readonly LyricLine[], groupId: string, instanceIdx: number): number | null {
	return instanceBounds(attachedLinesOfInstance(lines, groupId, instanceIdx))?.begin ?? null;
}

function fullyTimedLines(lines: readonly LyricLine[], splitChar: string): LyricLine[] | null {
	const syncable = lines.filter((line) => isSyncableLine(line, splitChar));
	return syncable.length > 0 && syncable.every((line) => isLineFullyTimed(line, splitChar)) ? syncable : null;
}

function isInstanceFullyTimed(
	lines: readonly LyricLine[],
	groupId: string,
	instanceIdx: number,
	splitChar: string,
): boolean {
	return fullyTimedLines(attachedLinesOfInstance(lines, groupId, instanceIdx), splitChar) !== null;
}

// The instance that holds the timing to copy from: the first fully timed one among the candidates, preferring one synced
// word by word so copying never drops word timing.
function firstFullyTimedInstance(
	lines: readonly LyricLine[],
	groupId: string,
	candidates: readonly number[],
	splitChar: string,
): number | undefined {
	return candidates.length ? firstTimedIn(attachedByInstance(lines, groupId), candidates, splitChar) : undefined;
}

function firstTimedIn(
	instances: ReadonlyMap<number, LyricLine[]>,
	candidates: Iterable<number>,
	splitChar: string,
): number | undefined {
	let first: number | undefined;
	for (const instanceIdx of candidates) {
		const timed = fullyTimedLines(instances.get(instanceIdx) ?? [], splitChar);
		if (!timed) continue;
		if (timed.every(isWordSynced)) return instanceIdx;
		first ??= instanceIdx;
	}
	return first;
}

// Offset between two instances, measured only over template lines timed in both, so a line missing from one
// instance never shifts the anchor.
function instanceOffset(lines: readonly LyricLine[], groupId: string, from: number, to: number): number | null {
	const instances = attachedByInstance(lines, groupId);
	return offsetBetweenInstanceLines(instances.get(from) ?? [], instances.get(to) ?? []);
}

function slotTimes(lines: readonly LyricLine[]) {
	return lines.map((line) => [line.templateLineIdx, instanceBounds([line])?.begin] as const);
}

// Keep every source in song order. The last target line wins if the instance repeats a slot.
function offsetOf(from: ReturnType<typeof slotTimes>, to: ReadonlyMap<number | undefined, number | undefined>) {
	let fromStart = Number.POSITIVE_INFINITY;
	let toStart = Number.POSITIVE_INFINITY;
	for (const [slot, before] of from) {
		const after = to.get(slot);
		if (before === undefined || after === undefined) continue;
		fromStart = Math.min(fromStart, before);
		toStart = Math.min(toStart, after);
	}
	return Number.isFinite(fromStart) ? toStart - fromStart : null;
}

function offsetBetweenInstanceLines(fromLines: readonly LyricLine[], toLines: readonly LyricLine[]): number | null {
	return offsetOf(slotTimes(fromLines), new Map(slotTimes(toLines)));
}

// -- Timing -------------------------------------------------------------------

function timingChanged(before: LyricLine | undefined, after: LyricLine): boolean {
	if (!before) return false;
	return (
		!isStructurallyEqual(mainBounds(before), mainBounds(after)) ||
		!isStructurallyEqual(bgBounds(before), bgBounds(after)) ||
		!isStructurallyEqual(withoutWordIds(roleWords(before, "main")), withoutWordIds(roleWords(after, "main"))) ||
		!isStructurallyEqual(withoutWordIds(roleWords(before, "bg")), withoutWordIds(roleWords(after, "bg")))
	);
}

// -- Time range ---------------------------------------------------------------

function wholeSongRange(duration: number): TimeRange {
	return { min: 0, max: songEndOrUnbounded(duration) };
}

function timeRangeResolver(
	lines: readonly LyricLine[],
	groups: readonly LinkGroup[],
	duration: number,
): (line: LyricLine) => TimeRange {
	const wholeSong = wholeSongRange(duration);
	if (groups.length === 0) return () => wholeSong;
	const groupsById = new Map(groups.map((group) => [group.id, group]));
	const rangeByInstance = new Map<string, TimeRange>();
	return (line) => {
		if (!isLinked(line) || line.detached) return wholeSong;
		const { groupId, instanceIdx } = line;
		const group = groupsById.get(groupId);
		if (!group || !sharesTiming(group, instanceIdx)) return wholeSong;
		const key = instanceKey(groupId, instanceIdx);
		const known = rangeByInstance.get(key);
		if (known) return known;
		const instances = attachedByInstance(lines, groupId);
		const range = { min: 0, max: wholeSong.max };
		rangeByInstance.set(key, range);
		const current = instances.get(instanceIdx);
		if (!current) return range;
		const source = slotTimes(current);
		for (const [idx, other] of instances) {
			if (idx === instanceIdx || !sharesTiming(group, idx)) continue;
			const offset = offsetOf(source, new Map(slotTimes(other)));
			if (offset === null) continue;
			range.min = Math.max(range.min, -offset);
			range.max = Math.min(range.max, wholeSong.max - offset);
		}
		return range;
	};
}

// -- Exports ------------------------------------------------------------------

export {
	attachedByInstance,
	attachedLinesOfInstance,
	firstFullyTimedInstance,
	firstTimedIn,
	instanceOffset,
	instanceStart,
	instancesInLineOrder,
	isInstanceFullyTimed,
	isSharedLine,
	keepsOwnTiming,
	linesByGroup,
	offsetBetweenInstanceLines,
	sharedInstancesInLineOrder,
	sharesTiming,
	timeRangeResolver,
	timingChanged,
	UNBOUNDED_TIME_RANGE,
	wholeSongRange,
};
export type { TimeRange };
