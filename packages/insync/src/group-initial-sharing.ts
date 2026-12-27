import type { LinkGroup } from "./group";
import { withSharing } from "./group-own-timing";
import { sameTime } from "./group-same-timing";
import { type SharingOutcome, realignSharedInstances } from "./group-shared-placement";
import { attachedByInstance, firstTimedIn, offsetBetweenInstanceLines } from "./group-shared-timing";
import { instanceBounds } from "./instance-bounds";
import type { LyricLine } from "./line";
import { drawnSyllables } from "./line-drawn-track";
import { mainTrack, roleWords } from "./line-track";
import type { WordTiming } from "./word-timing";

// -- Types --------------------------------------------------------------------

interface InitialGroupSharing extends SharingOutcome {
	group: LinkGroup;
	lines: LyricLine[];
}

// -- Comparison ---------------------------------------------------------------

function sameWords(a: readonly WordTiming[] | undefined, b: readonly WordTiming[] | undefined, offset: number) {
	if (!a || !b) return a === b;
	return (
		a.length === b.length &&
		a.every((word, i) => sameTime(word.begin, b[i].begin, offset) && sameTime(word.end, b[i].end, offset))
	);
}

function sameRelativeTiming(match: LyricLine, line: LyricLine, offset: number, splitChar: string): boolean {
	return (
		sameTime(mainTrack(match).begin, mainTrack(line).begin, offset) &&
		sameTime(mainTrack(match).end, mainTrack(line).end, offset) &&
		sameWords(roleWords(match, "main"), roleWords(line, "main"), offset) &&
		sameWords(drawnSyllables(match, "bg", splitChar), drawnSyllables(line, "bg", splitChar), offset)
	);
}

// -- Sharing ------------------------------------------------------------------

function instancesWithDifferentTiming(lines: readonly LyricLine[], groupId: string, splitChar: string): number[] {
	const instances = attachedByInstance(lines, groupId);
	const timed: number[] = [];
	for (const [idx, rows] of instances) if (instanceBounds(rows)) timed.push(idx);
	const source = firstTimedIn(instances, timed, splitChar) ?? timed[0];
	if (source === undefined) return [];
	const reference = instances.get(source) ?? [];
	const bySlot = new Map(reference.map((line) => [line.templateLineIdx, line]));
	return timed.filter((idx) => {
		if (idx === source) return false;
		const other = instances.get(idx) ?? [];
		const offset = offsetBetweenInstanceLines(reference, other);
		if (offset === null) return true;
		return !other.every((line) => {
			const match = bySlot.get(line.templateLineIdx);
			return !match || sameRelativeTiming(match, line, offset, splitChar);
		});
	});
}

function initialGroupSharing(
	lines: LyricLine[],
	group: LinkGroup,
	settingOn: boolean,
	splitChar: string,
	songEnd = Number.POSITIVE_INFINITY,
): InitialGroupSharing {
	if (!settingOn) return { group, lines, keptOwnTiming: [], replaced: [] };
	const shared = withSharing(group, { sharesTiming: true });
	const differing = instancesWithDifferentTiming(lines, group.id, splitChar);
	const realigned = realignSharedInstances(lines, [shared], group.id, differing, splitChar, songEnd);
	const ownTimingInstances = realigned.keptOwnTiming.map((kept) => kept.instanceIdx);
	return {
		...realigned,
		group: ownTimingInstances.length ? withSharing(group, { sharesTiming: true, ownTimingInstances }) : shared,
	};
}

// -- Exports ------------------------------------------------------------------

export { initialGroupSharing };
