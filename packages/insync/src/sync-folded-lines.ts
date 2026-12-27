import type { LinkGroup } from "./group";
import type { LyricLine } from "./line";
import type { SyncCursor } from "./sync-cursor";
import { instancesWithSharedAnchors } from "./sync-shared-anchor";

// -- Functions ----------------------------------------------------------------

// A shared instance placed by one tap shows only its first line, unless the cursor re-records inside it.
function foldedLineIds(
	lines: readonly LyricLine[],
	groups: readonly LinkGroup[],
	cursor: SyncCursor,
	splitChar: string,
): Set<string> {
	const folded = new Set<string>();
	for (const { indices, syncableIndices } of instancesWithSharedAnchors(lines, groups, splitChar)) {
		const anchor = syncableIndices[0];
		const onAnchor = cursor.lineIndex === anchor && cursor.wordIndex === 0;
		if (indices.includes(cursor.lineIndex) && !onAnchor) continue;
		for (const index of indices) if (index !== anchor) folded.add(lines[index].id);
	}
	return folded;
}

// -- Exports ------------------------------------------------------------------

export { foldedLineIds };
