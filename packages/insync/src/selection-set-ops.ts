import { sameAddress } from "./selection-identity";
import type { SyllableAddress } from "./selection-model";

// -- Set operations -----------------------------------------------------------

function toggleAddress<A extends SyllableAddress>(addresses: A[], address: A): A[] {
	if (addresses.some((a) => sameAddress(a, address))) return addresses.filter((a) => !sameAddress(a, address));
	return [...addresses, address];
}

// Union of two address lists, deduped. Existing entries keep their position; incoming entries are appended only when not already present.
function mergeAddresses<A extends SyllableAddress>(existing: A[], incoming: A[]): A[] {
	const merged = [...existing];
	// A short extension of a selection is cheaper to scan directly.
	if (incoming.length < 64) {
		for (const address of incoming) {
			if (!merged.some((a) => sameAddress(a, address))) merged.push(address);
		}
		return merged;
	}

	// Index just the additions. Deleting on the way out keeps the first occurrence and its metadata.
	const pending = new Map<string, { word: Set<string>; bg: Set<string> }>();
	for (const { lineId, type, syllableId } of incoming) {
		let tracks = pending.get(lineId);
		if (!tracks) {
			tracks = { word: new Set(), bg: new Set() };
			pending.set(lineId, tracks);
		}
		tracks[type].add(syllableId);
	}
	for (const { lineId, type, syllableId } of existing) pending.get(lineId)?.[type].delete(syllableId);
	for (const address of incoming) {
		if (pending.get(address.lineId)?.[address.type].delete(address.syllableId)) merged.push(address);
	}
	return merged;
}

// -- Exports ------------------------------------------------------------------

export { mergeAddresses, toggleAddress };
