import type { TrackRole } from "./line";
import type { WordTiming } from "./word-timing";

// -- Constants ----------------------------------------------------------------

const WORD_ID_ALPHABET = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz-_";
// 60 random bits: a million syllables in one project collide with odds near 4 in 10 million.
const WORD_ID_LENGTH = 10;

// -- State --------------------------------------------------------------------

// One random fill serves many ids, so a large import costs no more than it did with UUIDs.
const randomPool = new Uint8Array(WORD_ID_LENGTH * 256);
let poolOffset = randomPool.length;

// -- Functions ----------------------------------------------------------------

function newWordId(): string {
	if (poolOffset === randomPool.length) {
		crypto.getRandomValues(randomPool);
		poolOffset = 0;
	}
	let id = "";
	for (let index = poolOffset; index < poolOffset + WORD_ID_LENGTH; index++) {
		id += WORD_ID_ALPHABET[randomPool[index] & 63];
	}
	poolOffset += WORD_ID_LENGTH;
	return id;
}

// A line-synced track shows one word; its id follows the line and track so timing edits keep it.
function lineTimingWordId(lineId: string, role: TrackRole = "main"): string {
	return role === "main" ? `${lineId}:line` : `${lineId}:bg-line`;
}

function withNewId(word: WordTiming): WordTiming {
	return { ...word, id: newWordId() };
}

// The first piece of a split keeps the word's id and its kept TTML data; the others are new words.
function withSplitIds(pieces: readonly WordTiming[]): WordTiming[] {
	return pieces.map((piece, index) => {
		if (index === 0) return piece;
		const { passthrough: _kept, ...newWord } = piece;
		return withNewId(newWord);
	});
}

// Words joining a track keep their ids; one the track already holds becomes a new word.
function withFreeIds(incoming: WordTiming[], existing: readonly { id: string }[]): WordTiming[] {
	if (incoming.length === 1) {
		const word = incoming[0];
		return existing.some(({ id }) => id === word.id) ? [withNewId(word)] : incoming;
	}
	const taken = new Set<string>();
	for (const word of existing) taken.add(word.id);
	let result = incoming;
	for (let i = 0; i < incoming.length; i++) {
		const word = incoming[i];
		if (taken.has(word.id)) {
			if (result === incoming) result = incoming.slice();
			result[i] = withNewId(word);
		}
		taken.add(result[i].id);
	}
	return result;
}

// A copy into another line keeps that line's ids by position, so its words stay the same words; any other copy
// is new words. Lines never share ids, so words joined from two lines never clash.
function withIdsOf(
	words: WordTiming[] | undefined,
	target: readonly { id: string }[] | undefined,
): WordTiming[] | undefined {
	if (!words) return words;
	return words.map((word, index) => ({
		...word,
		id: target?.length === words.length ? target[index].id : newWordId(),
	}));
}

// For comparing words by content and timing alone.
function withoutWordIds(words: readonly WordTiming[] | undefined): Omit<WordTiming, "id">[] | undefined {
	return words?.map(({ id: _id, ...word }) => word);
}

// -- Exports ------------------------------------------------------------------

export { lineTimingWordId, newWordId, withFreeIds, withIdsOf, withNewId, withoutWordIds, withSplitIds };
