import { belongsToInstance, isLinked } from "./instance-predicates";
import type { LyricLine } from "./line";
import { lineLookup } from "./selection-resolve";

// -- Functions ----------------------------------------------------------------

// The one instance every selected word sits in, or null when they span several or none.
function currentInstanceFromSelection(
	lines: LyricLine[],
	selectedWords: ReadonlyArray<{ lineId: string }>,
): { groupId: string; instanceIdx: number } | null {
	if (selectedWords.length === 0) return null;
	const selectedLine = lineLookup(lines, selectedWords.length);
	const first = selectedLine(selectedWords[0].lineId);
	if (!first || !isLinked(first)) return null;
	const { groupId, instanceIdx } = first;
	for (let i = 1; i < selectedWords.length; i++) {
		if (selectedWords[i].lineId === selectedWords[i - 1].lineId) continue;
		const line = selectedLine(selectedWords[i].lineId);
		if (!line || !belongsToInstance(line, groupId, instanceIdx)) return null;
	}
	return { groupId, instanceIdx };
}

// -- Exports ------------------------------------------------------------------

export { currentInstanceFromSelection };
