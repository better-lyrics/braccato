import type { LineUpdate, LyricLine } from "./line";

// -- Functions ----------------------------------------------------------------

function applyLineUpdates(lines: readonly LyricLine[], updates: readonly LineUpdate[]): LyricLine[] {
	const result = lines.slice();
	if (!updates.length) return result;
	// A closing tap edits one row. Skip the lookup table while still patching every occurrence of its id.
	if (updates.length === 1) {
		const [patch] = updates;
		for (let i = 0; i < lines.length; i++) {
			if (i in lines && lines[i].id === patch.id) result[i] = { ...lines[i], ...patch.updates };
		}
		return result;
	}

	const byId = new Map<string, Partial<LyricLine>>();
	for (const patch of updates) byId.set(patch.id, patch.updates);
	for (let i = 0; i < lines.length; i++) {
		if (!(i in lines)) continue;
		const update = byId.get(lines[i].id);
		if (update) result[i] = { ...lines[i], ...update };
	}
	return result;
}

// -- Exports ------------------------------------------------------------------

export { applyLineUpdates };
