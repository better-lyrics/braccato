import type { LanguagePiece, LanguagePieces, LanguageSide, LineLanguages } from "./language";
import { sidePieces, withPiecesOn } from "./language-side-pieces";
import { type TransliterationSlice, hasLexicalBoundaryAfter } from "./language-transliteration-format";
import type { LyricLine, Syllable } from "./line";
import { type WordTrack, backgroundTrack, mainTrack, roleWords } from "./line-track";
import type { WordTiming } from "./word-timing";

// -- Types --------------------------------------------------------------------

type PositionalPieces = readonly (LanguagePiece | undefined)[];

// -- Sides --------------------------------------------------------------------

function languageSide(type: WordTrack): LanguageSide {
	return type === "word" ? "main" : "bg";
}

function trackPieces(line: Pick<LyricLine, "languages">, side: LanguageSide): LanguagePieces | undefined {
	return sidePieces(line.languages, side);
}

// -- Reads --------------------------------------------------------------------

type Keyed = Pick<WordTiming, "id">;

function pieceOf(pieces: LanguagePieces | undefined, word: Keyed): LanguagePiece | undefined {
	return pieces?.[word.id];
}

function positionalPieces(words: readonly Keyed[], pieces: LanguagePieces | undefined): PositionalPieces {
	return words.map((word) => pieceOf(pieces, word));
}

function mappedPieces<T extends Keyed>(
	words: readonly T[],
	read: (word: T, index: number) => LanguagePiece | undefined,
): LanguagePieces | undefined {
	const entries: [string, LanguagePiece][] = [];
	words.forEach((word, index) => {
		const piece = read(word, index);
		if (piece) entries.push([word.id, piece]);
	});
	return entries.length ? Object.fromEntries(entries) : undefined;
}

function keyedPieces(words: readonly Keyed[], positional: PositionalPieces): LanguagePieces | undefined {
	return mappedPieces(words, (_, index) => positional[index]);
}

function hasReadings(pieces: LanguagePieces | undefined): boolean {
	for (const id in pieces) {
		if (Object.hasOwn(pieces, id) && pieces[id].text !== undefined) return true;
	}
	return false;
}

function mappedTransliteration(words: readonly Syllable[], pieces: LanguagePieces | undefined): string | null {
	if (!words.length) return null;
	let text = "";
	for (let index = 0; index < words.length; index++) {
		if (!(index in words)) continue;
		const piece = pieceOf(pieces, words[index]);
		if (piece?.text === undefined) return null;
		text += piece.text;
		if (index < words.length - 1) text += piece.joinerAfter ?? (hasLexicalBoundaryAfter(words, index) ? "  " : " ");
	}
	return text;
}

// -- Writes -------------------------------------------------------------------

// Every syllable takes its slice; the last keeps the joiner it already had to the syllable after the run.
function slicedPieces(
	words: readonly WordTiming[],
	slices: readonly TransliterationSlice[],
	pieces: LanguagePieces | undefined,
): LanguagePieces | undefined {
	return mappedPieces(words, (word, index) => {
		if (index < words.length - 1)
			return { text: slices[index]?.text ?? "", joinerAfter: slices[index]?.joinerAfter ?? "" };
		const outer = pieceOf(pieces, word)?.joinerAfter;
		return { text: slices[index]?.text ?? "", ...(outer !== undefined && { joinerAfter: outer }) };
	});
}

function mergedPieceText(run: readonly WordTiming[], pieces: LanguagePieces | undefined): string | undefined {
	let text = "";
	for (let index = 0; index < run.length; index++) {
		const piece = pieceOf(pieces, run[index]);
		const part = piece?.text?.trim();
		if (!part) return undefined;
		text += part;
		if (index < run.length - 1) text += piece?.joinerAfter ?? " ";
	}
	return text;
}

function mergedPiece(run: readonly WordTiming[], pieces: LanguagePieces | undefined): LanguagePiece | undefined {
	const text = mergedPieceText(run, pieces);
	const joinerAfter = run.length ? pieceOf(pieces, run[run.length - 1])?.joinerAfter : undefined;
	if (text === undefined && joinerAfter === undefined) return undefined;
	return { ...(text !== undefined && { text }), ...(joinerAfter !== undefined && { joinerAfter }) };
}

// Syllables merged into one keep the first one's id, so each one after a merge covers the syllables from its id up
// to the next one's. A syllable the old words never held has no piece.
function regroupedPieces(
	before: readonly WordTiming[],
	after: readonly WordTiming[],
	pieces: LanguagePieces | undefined,
): LanguagePieces | undefined {
	if (!pieces) return undefined;
	const indexById = new Map<string, number>();
	before.forEach((word, index) => indexById.set(word.id, index));
	return mappedPieces(after, (word, index) => {
		const start = indexById.get(word.id);
		if (start === undefined) return undefined;
		const next = index + 1 < after.length ? indexById.get(after[index + 1].id) : before.length;
		return next !== undefined && next > start + 1
			? mergedPiece(before.slice(start, next), pieces)
			: pieceOf(pieces, before[start]);
	});
}

function regroupedLanguages(
	line: LyricLine,
	aligned: LyricLine,
	side: LanguageSide,
	before: readonly WordTiming[],
	after: readonly WordTiming[],
): LineLanguages | undefined {
	return withPiecesOn(line.languages, side, regroupedPieces(before, after, trackPieces(aligned, side)));
}

// A write that replaced some syllables drops their pieces; syllables it kept as they were keep theirs.
function withKeptSyllablePieces(
	line: LyricLine,
	side: LanguageSide,
	before: readonly WordTiming[],
	after: readonly WordTiming[],
): LineLanguages | undefined {
	const pieces = trackPieces(line, side);
	if (!pieces) return withPiecesOn(line.languages, side, undefined);
	const kept = new Set(before);
	const remaining = mappedPieces(after, (word) => (kept.has(word) ? pieceOf(pieces, word) : undefined));
	return withPiecesOn(line.languages, side, remaining);
}

// Languages copied to a linked line keep that line's own pieces: they are keyed to its own syllables.
function withOwnPieces(languages: LineLanguages | undefined, line: LyricLine): LineLanguages | undefined {
	const main = withPiecesOn(languages, "main", trackPieces(line, "main"));
	// Removing a background's last field moves any new readings to heldReadings.
	const cleared = withPiecesOn(main, "bg", undefined);
	const bg = trackPieces(line, "bg");
	return bg ? withPiecesOn(cleared, "bg", bg) : cleared;
}

function withAddedPieces(
	languages: LineLanguages | undefined,
	side: LanguageSide,
	added: LanguagePieces,
): LineLanguages | undefined {
	if (Object.keys(added).length === 0) return languages;
	return withPiecesOn(languages, side, { ...sidePieces(languages, side), ...added });
}

// A line given another line's syllables takes that line's readings too, by position.
function withReadingsOf(line: LyricLine, source: LyricLine): LineLanguages | undefined {
	const copied = (side: LanguageSide) => {
		const pieces = trackPieces(source, side);
		if (!pieces) return undefined;
		const words = roleWords(line, side);
		const from = roleWords(source, side);
		return words && from && mappedPieces(words, (_, index) => from[index] && pieceOf(pieces, from[index]));
	};
	const main = withPiecesOn(line.languages, "main", copied("main"));
	return withPiecesOn(main, "bg", copied("bg"));
}

// -- Orphans ------------------------------------------------------------------

function ownedPieces(
	pieces: LanguagePieces | undefined,
	words: readonly Syllable[] | undefined,
): LanguagePieces | undefined {
	if (!pieces) return undefined;
	const keys = Object.keys(pieces);
	if (keys.every((id, index) => words?.[index]?.id === id)) return pieces;
	const ids = new Set(words?.map((word) => word.id));
	const kept = keys.filter((id) => ids.has(id));
	if (kept.length === keys.length) return pieces;
	return kept.length ? Object.fromEntries(kept.map((id) => [id, pieces[id]])) : undefined;
}

// A piece is kept only while its syllable is on that side of the line, timed or not, so a resync maps it again.
function withoutOrphanPieces<T extends LyricLine>(line: T): T {
	const main = trackPieces(line, "main");
	const bg = trackPieces(line, "bg");
	const ownedMain = ownedPieces(main, mainTrack(line).syllables);
	const ownedBg = ownedPieces(bg, backgroundTrack(line)?.syllables);
	if (ownedMain === main && ownedBg === bg) return line;
	return { ...line, languages: withPiecesOn(withPiecesOn(line.languages, "main", ownedMain), "bg", ownedBg) };
}

// -- Exports ------------------------------------------------------------------

export type { PositionalPieces };
export {
	hasReadings,
	keyedPieces,
	languageSide,
	mappedTransliteration,
	mergedPiece,
	pieceOf,
	positionalPieces,
	regroupedLanguages,
	regroupedPieces,
	slicedPieces,
	trackPieces,
	withAddedPieces,
	withKeptSyllablePieces,
	withOwnPieces,
	withoutOrphanPieces,
	withReadingsOf,
};
