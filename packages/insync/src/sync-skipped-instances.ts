import type { LinkGroup } from "./group";
import type { LyricLine } from "./line";
import { type SyncCursor, nextSyncableLineIndex } from "./sync-cursor";
import { instancesWithSharedAnchors } from "./sync-shared-anchor";

// -- Types --------------------------------------------------------------------

interface SkippedInstance {
	groupId: string;
	instanceIdx: number;
	lineIds: string[];
	syncableLineCount: number;
	firstLineIndex: number;
	lastLineIndex: number;
}

interface ReRecording {
	lineIds: readonly string[];
}

interface SyncPosition {
	cursor: SyncCursor;
	jumped: boolean;
}

// -- Functions ----------------------------------------------------------------

// A placed shared instance is skipped when a tap on its first word would place it again from another instance.
function skippedSharedInstances(
	lines: readonly LyricLine[],
	groups: readonly LinkGroup[],
	splitChar: string,
): SkippedInstance[] {
	const skipped: SkippedInstance[] = [];
	const anchors = instancesWithSharedAnchors(lines, groups, splitChar);
	for (const { groupId, instanceIdx, indices, syncableIndices, placed } of anchors) {
		if (!placed) continue;
		skipped.push({
			groupId,
			instanceIdx,
			lineIds: indices.map((index) => lines[index].id),
			syncableLineCount: syncableIndices.length,
			firstLineIndex: syncableIndices[0],
			lastLineIndex: indices[indices.length - 1],
		});
	}
	return skipped;
}

function skippedInstanceOfLine(
	skippedInstances: readonly SkippedInstance[],
	line: LyricLine | undefined,
): SkippedInstance | undefined {
	return line && skippedInstances.find((instance) => instance.lineIds.includes(line.id));
}

// The instance a jump lands in, recorded by its line ids so the cursor may stay inside it to re-record it.
function reRecordingAt(
	skippedInstances: readonly SkippedInstance[],
	lines: readonly LyricLine[],
	lineIndex: number,
): ReRecording | undefined {
	const skipped = skippedInstanceOfLine(skippedInstances, lines[lineIndex]);
	return skipped && { lineIds: skipped.lineIds };
}

function isReRecording(reRecording: ReRecording | undefined, skipped: SkippedInstance): boolean {
	return (
		reRecording?.lineIds.length === skipped.lineIds.length &&
		reRecording.lineIds.every((id, index) => id === skipped.lineIds[index])
	);
}

function keptReRecording(
	reRecording: ReRecording | undefined,
	lines: readonly LyricLine[],
	cursor: SyncCursor,
): ReRecording | undefined {
	const line = lines[cursor.lineIndex];
	return line && reRecording?.lineIds.includes(line.id) ? reRecording : undefined;
}

// A cursor left inside a skipped instance (for example by grouping mid-sync) resumes after it, so a tap never re-records
// it, unless the user jumped into that instance to re-record it.
function syncPositionPastSkipped(
	lines: readonly LyricLine[],
	skippedInstances: readonly SkippedInstance[],
	cursor: SyncCursor,
	jumped: boolean,
	splitChar: string,
	reRecording?: ReRecording,
): SyncPosition {
	const unchanged = { cursor, jumped };
	if (jumped) return unchanged;
	const skipped = skippedInstanceOfLine(skippedInstances, lines[cursor.lineIndex]);
	if (!skipped) return unchanged;
	if (isReRecording(reRecording, skipped)) return unchanged;
	if (cursor.lineIndex === skipped.firstLineIndex && cursor.wordIndex === 0) return unchanged;
	return {
		cursor: { lineIndex: nextSyncableLineIndex(lines, skipped.lastLineIndex, splitChar), wordIndex: 0 },
		jumped: true,
	};
}

// -- Exports ------------------------------------------------------------------

export { keptReRecording, reRecordingAt, skippedSharedInstances, syncPositionPastSkipped };
export type { ReRecording, SkippedInstance };
