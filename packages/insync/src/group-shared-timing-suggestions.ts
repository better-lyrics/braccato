import type { LinkGroup } from "./group";
import { initialGroupSharing } from "./group-initial-sharing";
import { attachedByInstance, firstTimedIn, linesByGroup } from "./group-shared-timing";
import { instanceBounds } from "./instance-bounds";
import { instanceName } from "./instance-name";
import type { LyricLine } from "./line";

// -- Types --------------------------------------------------------------------

interface SharedTimingSuggestion {
	fingerprint: string;
	groupId: string;
	label: string;
	sourceName: string;
	changingCount: number;
	replacedCount: number;
}

// -- Functions ----------------------------------------------------------------

function sharedTimingSuggestion(
	lines: LyricLine[],
	group: LinkGroup,
	songEnd: number,
	splitChar: string,
): SharedTimingSuggestion | null {
	const instances = attachedByInstance(lines, group.id);
	const source = firstTimedIn(instances, instances.keys(), splitChar);
	if (source === undefined) return null;
	let untimedCount = 0;
	for (const rows of instances.values()) if (!instanceBounds(rows)) untimedCount++;
	if (untimedCount === 0) return null;
	const sharing = initialGroupSharing(lines, group, true, splitChar, songEnd);
	const changed = sharing.lines.filter((line, index) => line !== lines[index]);
	const written = new Set(changed.map((line) => line.instanceIdx));
	return {
		fingerprint: `shared-timing:${group.id}`,
		groupId: group.id,
		label: group.label,
		sourceName: instanceName(lines, group, source),
		changingCount: untimedCount + written.size,
		replacedCount: sharing.replaced.length,
	};
}

function sharedTimingSuggestions(
	lines: LyricLine[],
	groups: readonly LinkGroup[],
	splitChar: string,
	songEnd = Number.POSITIVE_INFINITY,
): SharedTimingSuggestion[] {
	const unshared = groups.filter((group) => !group.sharesTiming);
	if (!unshared.length) return [];
	const grouped = linesByGroup(lines);
	return unshared.flatMap(
		(group) => sharedTimingSuggestion(grouped.get(group.id) ?? [], group, songEnd, splitChar) ?? [],
	);
}

// -- Exports ------------------------------------------------------------------

export { sharedTimingSuggestions };
export type { SharedTimingSuggestion };
