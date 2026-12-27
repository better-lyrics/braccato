import type { LinkGroup } from "./group";
import { endsAfter, hasNegativeTime, offsetTimingFields } from "./group-offset-timing";
import { replacedInstances } from "./group-replaced-instances";
import { attachedByInstance, firstTimedIn, offsetBetweenInstanceLines, sharesTiming } from "./group-shared-timing";
import { instanceBounds } from "./instance-bounds";
import type { LineUpdate, LyricLine } from "./line";
import { applyLineUpdates } from "./line-apply-line-updates";
import { mainBounds } from "./line-bounds";
import { drawnSyllables } from "./line-drawn-track";
import { isWordSynced } from "./line-predicates";
import { isSyncableLine } from "./line-sync-progress";

// -- Types --------------------------------------------------------------------

type RealignRefusal =
	| "no-fully-synced-instance"
	| "no-common-timed-line"
	| "before-song-start"
	| "past-song-end"
	| "would-lose-word-timing";

type Realignment = { updates: LineUpdate[] } | { refusal: RealignRefusal };

interface KeptOwnTiming {
	instanceIdx: number;
	refusal: RealignRefusal;
}

interface SharingOutcome {
	keptOwnTiming: KeptOwnTiming[];
	replaced: number[];
}

interface RealignedInstances extends SharingOutcome {
	lines: LyricLine[];
}

// -- Helpers ------------------------------------------------------------------

function referenceLines(
	instances: ReadonlyMap<number, LyricLine[]>,
	groups: readonly LinkGroup[],
	groupId: string,
	excluding: number,
	splitChar: string,
): LyricLine[] | null {
	const group = groups.find((candidate) => candidate.id === groupId);
	if (!group || !sharesTiming(group, excluding)) return null;
	const others = [...instances.keys()].filter((idx) => idx !== excluding && sharesTiming(group, idx));
	const reference = firstTimedIn(instances, others, splitChar);
	return reference === undefined ? null : (instances.get(reference) ?? null);
}

function copyInstanceTiming(source: LyricLine[], target: LyricLine[], offset: number): LineUpdate[] {
	const bySlot = new Map(source.map((line) => [line.templateLineIdx, line]));
	const updates: LineUpdate[] = [];
	for (const line of target) {
		const from = bySlot.get(line.templateLineIdx);
		if (from) updates.push({ id: line.id, updates: offsetTimingFields(from, offset, line) });
	}
	return updates;
}

function startsBeforeSong(updates: readonly LineUpdate[]): boolean {
	return updates.some((update) => hasNegativeTime(update.updates));
}

function dropsWordTiming(lines: readonly LyricLine[], updates: readonly LineUpdate[], splitChar: string): boolean {
	const byId = new Map(lines.map((line) => [line.id, line]));
	return updates.some(({ id, updates: copied }) => {
		const target = byId.get(id);
		if (!target) return false;
		const after = { ...target, ...copied };
		const dropsMain = isWordSynced(target) && !isWordSynced(after);
		return (
			dropsMain ||
			(drawnSyllables(target, "bg", splitChar).length > 0 && drawnSyllables(after, "bg", splitChar).length === 0)
		);
	});
}

function runsPastSong(updates: readonly LineUpdate[], songEnd: number): boolean {
	return updates.some((update) => endsAfter(update.updates, songEnd));
}

// -- Placing ------------------------------------------------------------------

// `anchorTime` is where the main vocal of the instance's first syncable line begins, the word a sync tap lands on.
function placeSharedInstance(
	lines: readonly LyricLine[],
	groups: readonly LinkGroup[],
	groupId: string,
	instanceIdx: number,
	anchorTime: number,
	splitChar: string,
	songEnd = Number.POSITIVE_INFINITY,
): LineUpdate[] {
	const instances = attachedByInstance(lines, groupId);
	const reference = referenceLines(instances, groups, groupId, instanceIdx, splitChar);
	if (!reference) return [];
	const target = instances.get(instanceIdx) ?? [];
	const anchorLine = target.find((line) => isSyncableLine(line, splitChar));
	const referenceLine = reference.find((line) => line.templateLineIdx === anchorLine?.templateLineIdx);
	const referenceTime = referenceLine ? mainBounds(referenceLine)?.begin : undefined;
	if (referenceTime === undefined) return [];
	const updates = copyInstanceTiming(reference, target, anchorTime - referenceTime);
	return startsBeforeSong(updates) || runsPastSong(updates, songEnd) ? [] : updates;
}

// An instance with no timing has nothing to realign (no updates); a timed one that cannot take the shared timing is refused.
function realignSharedInstance(
	lines: readonly LyricLine[],
	groups: readonly LinkGroup[],
	groupId: string,
	instanceIdx: number,
	splitChar: string,
	songEnd = Number.POSITIVE_INFINITY,
): Realignment {
	const instances = attachedByInstance(lines, groupId);
	const target = instances.get(instanceIdx) ?? [];
	if (!instanceBounds(target)) return { updates: [] };
	const reference = referenceLines(instances, groups, groupId, instanceIdx, splitChar);
	if (!reference) return { refusal: "no-fully-synced-instance" };
	const offset = offsetBetweenInstanceLines(reference, target);
	if (offset === null) return { refusal: "no-common-timed-line" };
	const updates = copyInstanceTiming(reference, target, offset);
	if (dropsWordTiming(target, updates, splitChar)) return { refusal: "would-lose-word-timing" };
	if (startsBeforeSong(updates)) return { refusal: "before-song-start" };
	if (runsPastSong(updates, songEnd)) return { refusal: "past-song-end" };
	return { updates };
}

function realignSharedInstances(
	lines: LyricLine[],
	groups: readonly LinkGroup[],
	groupId: string,
	instanceIdxs: readonly number[],
	splitChar: string,
	songEnd = Number.POSITIVE_INFINITY,
): RealignedInstances {
	let nextLines = lines;
	const keptOwnTiming: KeptOwnTiming[] = [];
	for (const instanceIdx of instanceIdxs) {
		const realignment = realignSharedInstance(nextLines, groups, groupId, instanceIdx, splitChar, songEnd);
		if ("refusal" in realignment) keptOwnTiming.push({ instanceIdx, refusal: realignment.refusal });
		else if (realignment.updates.length) nextLines = applyLineUpdates(nextLines, realignment.updates);
	}
	const replaced = replacedInstances(lines, nextLines, splitChar).flatMap((instance) =>
		instance.groupId === groupId ? [instance.instanceIdx] : [],
	);
	return { lines: nextLines, keptOwnTiming, replaced };
}

// -- Exports ------------------------------------------------------------------

export { placeSharedInstance, realignSharedInstance, realignSharedInstances };
export type { KeptOwnTiming, RealignRefusal, SharingOutcome };
