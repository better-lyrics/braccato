import type { LyricLine } from "./line";
import { drawnSyllables } from "./line-drawn-track";
import { type WordTrack, trackRole } from "./line-track";
import type { SyllableAddress } from "./selection-model";
import type { WordTiming } from "./word-timing";

// -- Types --------------------------------------------------------------------

// Where an address sits in one lines array; valid only for that array.
interface ResolvedAddress extends SyllableAddress {
	lineIndex: number;
	wordIndex: number;
}

type Identified = readonly { id: string }[];
const indexes = new WeakMap<Identified, { ids: string[]; index: Map<string, number> }>();

// Validate ids once per batch. Replacing a row or syllable with the same id keeps the index valid.
// A later duplicate wins, even when the original entry still has the right id.
function indexById(items: Identified): Map<string, number> {
	const known = indexes.get(items);
	if (known?.ids.length === items.length) {
		let i = 0;
		while (i < items.length && known.ids[i] === items[i].id) i++;
		if (i === items.length) return known.index;
	}
	const ids = new Array<string>(items.length);
	const index = new Map<string, number>();
	for (let i = 0; i < items.length; i++) {
		ids[i] = items[i].id;
		index.set(ids[i], i);
	}
	indexes.set(items, { ids, index });
	return index;
}

function resolveLineIndex(lines: readonly LyricLine[], lineId: string): number | undefined {
	for (let i = lines.length - 1; i >= 0; i--) if (lines[i].id === lineId) return i;
	return undefined;
}

// A lookup belongs to one edit or selection. A tap can skip building the index.
function lineLookup(lines: readonly LyricLine[], count?: number) {
	if (count !== undefined && count <= 2) return (id: string) => lines.findLast((line) => line.id === id);
	let index: Map<string, number> | undefined;
	return (id: string) => {
		index ??= indexById(lines);
		const position = index.get(id);
		return position === undefined ? undefined : lines[position];
	};
}

function addressOf(line: Pick<LyricLine, "id">, type: WordTrack, word: Pick<WordTiming, "id">): SyllableAddress {
	return { lineId: line.id, type, syllableId: word.id };
}

function toAddress({ lineId, type, syllableId }: SyllableAddress): SyllableAddress {
	return { lineId, type, syllableId };
}

function resolvedAt(
	lines: readonly LyricLine[],
	lineIndex: number,
	type: WordTrack,
	wordIndex: number,
	splitChar: string,
): ResolvedAddress | null {
	const line = lines[lineIndex];
	const word = line ? drawnSyllables(line, trackRole(type), splitChar)[wordIndex] : undefined;
	return word ? { lineId: line.id, type, syllableId: word.id, lineIndex, wordIndex } : null;
}

// For transient index-based input (drag data, keyboard traversal), named the way a selection names it.
function addressAt(
	lines: readonly LyricLine[],
	lineId: string,
	type: WordTrack,
	wordIndex: number,
	splitChar: string,
): ResolvedAddress | null {
	const lineIndex = resolveLineIndex(lines, lineId);
	return lineIndex === undefined ? null : resolvedAt(lines, lineIndex, type, wordIndex, splitChar);
}

function resolveAddress(
	lines: readonly LyricLine[],
	address: SyllableAddress,
	splitChar: string,
): ResolvedAddress | null {
	const lineIndex = resolveLineIndex(lines, address.lineId);
	if (lineIndex === undefined) return null;
	const words = drawnSyllables(lines[lineIndex], trackRole(address.type), splitChar);
	const wordIndex = indexById(words).get(address.syllableId);
	if (wordIndex === undefined) return null;
	const { lineId, type, syllableId } = address;
	return { lineId, type, syllableId, lineIndex, wordIndex };
}

function visitAddresses<A extends SyllableAddress>(
	lines: readonly LyricLine[],
	addresses: readonly A[],
	splitChar: string,
	visit: (address: A, index: number, lineIndex: number, wordIndex: number) => void,
) {
	// A run of addresses in a lane shares both indexes, including across a stale syllable.
	let byId: Map<string, number> | undefined;
	let previous: SyllableAddress | undefined;
	let lineIndex = -1;
	let words: Map<string, number> | undefined;
	for (let i = 0; i < addresses.length; i++) {
		if (!(i in addresses)) continue;
		const address = addresses[i];
		const { lineId, type, syllableId } = address;
		if (!previous || previous.lineId !== lineId || previous.type !== type) {
			previous = address;
			byId ??= indexById(lines);
			lineIndex = byId.get(lineId) ?? -1;
			words = lineIndex < 0 ? undefined : indexById(drawnSyllables(lines[lineIndex], trackRole(type), splitChar));
		}
		const wordIndex = words?.get(syllableId);
		if (wordIndex !== undefined) visit(address, i, lineIndex, wordIndex);
	}
}

function resolveAddresses(
	lines: readonly LyricLine[],
	addresses: readonly SyllableAddress[],
	splitChar: string,
): ResolvedAddress[] {
	const resolved: ResolvedAddress[] = [];
	visitAddresses(lines, addresses, splitChar, ({ lineId, type, syllableId }, _, lineIndex, wordIndex) => {
		resolved.push({ lineId, type, syllableId, lineIndex, wordIndex });
	});
	return resolved;
}

function wordAt(lines: readonly LyricLine[], address: SyllableAddress, splitChar: string): WordTiming | null {
	return wordLookup(lines, splitChar)(address);
}

function wordLookup(lines: readonly LyricLine[], splitChar: string) {
	const byId = lineLookup(lines);
	return ({ lineId, type, syllableId }: SyllableAddress): WordTiming | null => {
		const line = byId(lineId);
		return line
			? (drawnSyllables(line, trackRole(type), splitChar).find((word) => word.id === syllableId) ?? null)
			: null;
	};
}

// The same array when every address still resolves, so subscribers see no change.
function liveAddresses<A extends SyllableAddress>(lines: readonly LyricLine[], addresses: A[], splitChar: string): A[] {
	let live: A[] | undefined;
	let count = 0;
	visitAddresses(lines, addresses, splitChar, (address, index) => {
		if (!live && index !== count) live = addresses.slice(0, count);
		live?.push(address);
		count++;
	});
	return live ?? (count === addresses.length ? addresses : addresses.slice(0, count));
}

// -- Exports ------------------------------------------------------------------

export type { ResolvedAddress };
export {
	addressAt,
	addressOf,
	lineLookup,
	liveAddresses,
	resolveAddress,
	resolveAddresses,
	resolvedAt,
	resolveLineIndex,
	toAddress,
	wordAt,
	wordLookup,
};
