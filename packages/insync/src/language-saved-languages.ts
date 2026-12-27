import type { BackgroundLanguage, LanguagePieces, LineLanguage, LineLanguages } from "./language";
import { keyedPieces } from "./language-pieces";
import type { SavedLanguages, SavedPieces } from "./saved-line";

// -- Types --------------------------------------------------------------------

type Keyed = readonly { id: string }[];

interface SideSyllables {
	main: Keyed;
	bg: Keyed;
}

// -- Pieces -------------------------------------------------------------------

// Format 4 saves a reading by syllable position, since links carry no syllable ids.
function savedPieces(pieces: LanguagePieces | undefined, syllables: Keyed): SavedPieces | undefined {
	if (!pieces) return undefined;
	const positional = syllables.map((word) => pieces[word.id] ?? null);
	return positional.some((piece) => piece !== null) ? positional : undefined;
}

function piecesFromSaved(pieces: SavedPieces | undefined, syllables: Keyed): LanguagePieces | undefined {
	if (!pieces) return undefined;
	const positional = pieces.every((piece) => piece !== null) ? pieces : pieces.map((piece) => piece ?? undefined);
	return keyedPieces(syllables, positional);
}

// Saving and opening differ only in how each side's syllable readings are keyed.
type Side<P> = Omit<BackgroundLanguage, "pieces"> & { pieces?: P };
type Track<P> = Omit<LineLanguage, "main" | "bg"> & { main: Side<P> & { text: string }; bg?: Side<P> };
interface Languages<P> {
	translations?: Record<string, Track<P>>;
	transliteration?: Track<P>;
	heldReadings?: { main?: P; bg?: P };
}

function mapLanguages<P, U>(
	{ translations, transliteration, heldReadings, ...rest }: Languages<P>,
	syllables: SideSyllables,
	convert: (pieces: P | undefined, words: Keyed) => U | undefined,
): Languages<U> | undefined {
	const side = <T extends Side<P>>({ pieces, ...fields }: T, words: Keyed) => {
		const mapped: Omit<T, "pieces"> & { pieces?: U } = fields;
		const value = convert(pieces, words);
		if (value) mapped.pieces = value;
		return mapped;
	};
	const track = ({ main, bg, ...fields }: Track<P>): Track<U> => {
		const mapped: Track<U> = { ...fields, main: side(main, syllables.main) };
		if (bg) mapped.bg = side(bg, syllables.bg);
		return mapped;
	};

	const result: Languages<U> = rest;
	if (translations) {
		result.translations = Object.fromEntries(Object.keys(translations).map((key) => [key, track(translations[key])]));
	}
	if (transliteration) result.transliteration = track(transliteration);
	if (heldReadings) {
		const main = convert(heldReadings.main, syllables.main);
		const bg = convert(heldReadings.bg, syllables.bg);
		if (main || bg) result.heldReadings = { ...(main && { main }), ...(bg && { bg }) };
	}
	return Object.keys(result).length ? result : undefined;
}

function savedLanguages(languages: LineLanguages, syllables: SideSyllables): SavedLanguages | undefined {
	return mapLanguages(languages, syllables, savedPieces);
}

function languagesFromSaved(saved: SavedLanguages, syllables: SideSyllables): LineLanguages | undefined {
	return mapLanguages(saved, syllables, piecesFromSaved);
}

// -- Exports ------------------------------------------------------------------

export { languagesFromSaved, savedLanguages };
