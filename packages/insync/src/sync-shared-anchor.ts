import type { LinkGroup } from "./group";
import { sharesTiming } from "./group-shared-timing";
import { instanceBounds } from "./instance-bounds";
import { isAttachedToInstance, isLinked } from "./instance-predicates";
import type { LyricLine } from "./line";
import { isLineFullyTimed, isSyncableLine } from "./line-sync-progress";
import { type SyncCursor, nextSyncableLineIndex } from "./sync-cursor";

// -- Types --------------------------------------------------------------------

interface SharedAnchor {
	groupId: string;
	instanceIdx: number;
	resumeLineIndex: number;
}

interface AnchorInstance {
	groupId: string;
	instanceIdx: number;
	indices: number[];
	syncableIndices: number[];
	placed: boolean;
}

// -- Functions ----------------------------------------------------------------

/** Instances that a tap on the first syncable line can place, in group order then song order. */
function instancesWithSharedAnchors(
	lines: readonly LyricLine[],
	groups: readonly LinkGroup[],
	splitChar: string,
): AnchorInstance[] {
	if (!groups.some((group) => group.sharesTiming)) return [];
	// First attached line determines instance order, even when the lines are interleaved.
	const byGroup = new Map(groups.map((group) => [group.id, { group, instances: new Map<number, number[]>() }]));
	for (let i = 0; i < lines.length; i++) {
		const line = lines[i];
		if (!isLinked(line) || line.detached || Number.isNaN(line.instanceIdx)) continue;
		const entry = byGroup.get(line.groupId);
		if (!entry || !sharesTiming(entry.group, line.instanceIdx)) continue;
		const indices = entry.instances.get(line.instanceIdx);
		if (indices) indices.push(i);
		else entry.instances.set(line.instanceIdx, [i]);
	}

	const anchors: AnchorInstance[] = [];
	for (const group of groups) {
		const instances = byGroup.get(group.id)?.instances;
		if (!group.sharesTiming || !instances) continue;
		const candidates: AnchorInstance[] = [];
		for (const [instanceIdx, indices] of instances) {
			const syncableIndices = indices.filter((i) => isSyncableLine(lines[i], splitChar));
			if (!syncableIndices.length) continue;
			const placed = instanceBounds(indices.map((i) => lines[i])) !== null;
			candidates.push({ groupId: group.id, instanceIdx, indices, syncableIndices, placed });
		}
		// Placed instances need an earlier fully timed reference. Unplaced ones may use any other reference.
		const sources = candidates.filter(({ syncableIndices }) =>
			syncableIndices.every((i) => isLineFullyTimed(lines[i], splitChar)),
		);
		if (!sources.length) continue;
		for (const candidate of candidates) {
			const hasSource = candidate.placed
				? sources[0].indices[0] < candidate.indices[0]
				: sources[0] !== candidate || sources.length > 1;
			if (hasSource && sharesTiming(group, candidate.instanceIdx)) anchors.push(candidate);
		}
	}
	return anchors;
}

// The first word of a shared instance places the whole instance when another shared instance already holds the timing.
function sharedAnchorAt(
	lines: readonly LyricLine[],
	groups: readonly LinkGroup[],
	cursor: SyncCursor,
	splitChar: string,
): SharedAnchor | null {
	const line = lines[cursor.lineIndex];
	if (cursor.wordIndex !== 0 || !line || !isLinked(line)) return null;
	const { groupId, instanceIdx } = line;
	const group = groups.findLast((candidate) => candidate.id === groupId);
	if (!group || line.detached || !sharesTiming(group, instanceIdx)) return null;
	// Most taps inside a repeat have a preceding lyric nearby. They cannot place the whole repeat.
	for (let i = cursor.lineIndex - 1; i >= 0; i--) {
		if (isAttachedToInstance(lines[i], groupId, instanceIdx) && isSyncableLine(lines[i], splitChar)) return null;
	}
	const anchors = instancesWithSharedAnchors(lines, [group], splitChar);
	if (!anchors.some((instance) => instance.syncableIndices[0] === cursor.lineIndex)) return null;

	let resumeLineIndex = cursor.lineIndex;
	do {
		resumeLineIndex = nextSyncableLineIndex(lines, resumeLineIndex, splitChar);
	} while (resumeLineIndex < lines.length && isAttachedToInstance(lines[resumeLineIndex], groupId, instanceIdx));
	return { groupId, instanceIdx, resumeLineIndex };
}

// -- Exports ------------------------------------------------------------------

export { instancesWithSharedAnchors, sharedAnchorAt };
