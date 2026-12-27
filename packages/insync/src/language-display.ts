import type { LanguagePieces, LineLanguages } from "./language";
import { withAlignedTransliteration } from "./language-align";
import { lineTransliteration } from "./language-line-languages";
import { pieceOf, trackPieces } from "./language-pieces";
import {
	normalizeTransliterationForEditing,
	sourceWordCount,
	timedTransliterationSlice,
} from "./language-transliteration-format";
import type { LyricLine } from "./line";
import { backgroundText, lineText } from "./line-text";
import { roleWords } from "./line-track";
import { withRoleWords } from "./line-track-writes";
import { withoutSplitCharacter } from "./split-character-text";
import { spacedText } from "./word-spaced-words";
import { textParts } from "./word-text-parts";
import type { WordTiming } from "./word-timing";

type LanguageTextVariant = "original" | "transliteration";

function isLanguageTextVariant(value: unknown): value is LanguageTextVariant {
	return value === "original" || value === "transliteration";
}

interface LanguageDisplayLine {
	text: string;
	backgroundText?: string;
	words?: WordTiming[];
	backgroundWords?: WordTiming[];
	/** The line's languages with each timed syllable's reading aligned to the current text. */
	languages?: LineLanguages;
	wordTexts?: string[];
	backgroundWordTexts?: string[];
}

// Scratch slots for labels only; they never reach the store, so they need no fresh ids.
function sourceSlots(text: string, splitChar: string): WordTiming[] {
	const parts = textParts(text, splitChar);
	return parts.map(({ text, sep, joinsNext }, index) => ({
		id: `slot-${index}`,
		text,
		begin: index,
		end: index + 1,
		// Labels use a single space between words, even when the original separator is wider.
		sep: sep && index < parts.length - 1 ? " " : "",
		joinsNext,
	}));
}

function comparableText(value: string, splitChar: string): string {
	return withoutSplitCharacter(value, splitChar).replace(/\s+/g, " ").trim();
}

interface PiecedWords {
	words: WordTiming[];
	pieces: LanguagePieces | undefined;
}

function displayText({ words, pieces }: PiecedWords, index: number): string {
	const piece = pieceOf(pieces, words[index]);
	return timedTransliterationSlice({
		text: piece?.text || words[index].text,
		joinerAfter: index < words.length - 1 ? piece?.joinerAfter : undefined,
	}).text;
}

function displayAlignedText({ words, pieces }: PiecedWords, index: number, fallback: string): string {
	const word = words[index];
	const piece = pieceOf(pieces, word);
	const text = piece?.text ?? fallback;
	if (index === words.length - 1) return text;
	const timed = timedTransliterationSlice({
		text,
		joinerAfter: piece?.joinerAfter ?? (word.sep.endsWith(" ") ? "  " : " "),
	});
	return `${timed.text}${timed.joinerAfter ?? ""}`;
}

function piecedWords(line: LyricLine, side: "main" | "bg"): PiecedWords | undefined {
	const words = roleWords(line, side);
	return words && { words, pieces: trackPieces(line, side) };
}

function displayTrackTexts(
	originalText: string,
	aligned: PiecedWords | undefined,
	readSource: () => PiecedWords | undefined,
	splitChar: string,
): string[] {
	const timedText = aligned ? spacedText(aligned.words) : "";
	const coversFullTrack = comparableText(timedText, splitChar) === comparableText(originalText, splitChar);
	// Fully mapped tracks already have every label. Only align scratch slots for a fallback or an untimed suffix.
	const hasLabels =
		coversFullTrack && aligned?.pieces && aligned.words.every((word) => pieceOf(aligned.pieces, word)?.text != null);
	const source = hasLabels ? undefined : readSource();
	const sourceTexts = source?.words.map((_, index) => displayText(source, index)) ?? [];
	if (!aligned?.words.length) return sourceTexts;

	const covered = coversFullTrack ? sourceTexts.length : Math.min(sourceWordCount(timedText), sourceTexts.length);
	const useSourceFallback = aligned.words.length === covered;
	const timedTexts = aligned.words.map((word, index) =>
		displayAlignedText(aligned, index, useSourceFallback ? sourceTexts[index] : word.text),
	);
	return coversFullTrack ? timedTexts : [...timedTexts, ...sourceTexts.slice(covered)];
}

function getLanguageDisplayLine(line: LyricLine, variant: LanguageTextVariant, splitChar: string): LanguageDisplayLine {
	const transliteration = lineTransliteration(line);
	if (variant === "original" || !transliteration) {
		return {
			text: lineText(line, splitChar),
			backgroundText: backgroundText(line, splitChar),
			words: roleWords(line, "main"),
			backgroundWords: roleWords(line, "bg"),
		};
	}

	const alignedLine = withAlignedTransliteration(line, splitChar);
	const text = lineText(line, splitChar);
	const background = backgroundText(line, splitChar);
	let sourceLine: LyricLine | undefined;
	const sourceWords = (side: "main" | "bg") => {
		if (!sourceLine) {
			const main = withRoleWords(line, "main", sourceSlots(text, splitChar));
			const full = background ? withRoleWords(main, "bg", sourceSlots(background, splitChar)) : main;
			sourceLine = withAlignedTransliteration(full, splitChar);
		}
		return piecedWords(sourceLine, side);
	};

	return {
		text: transliteration.main.text ? normalizeTransliterationForEditing(transliteration.main.text) : text,
		backgroundText: transliteration.bg?.text ? normalizeTransliterationForEditing(transliteration.bg.text) : background,
		words: roleWords(alignedLine, "main"),
		backgroundWords: roleWords(alignedLine, "bg"),
		languages: alignedLine.languages,
		wordTexts: transliteration.main.text
			? displayTrackTexts(text, piecedWords(alignedLine, "main"), () => sourceWords("main"), splitChar)
			: undefined,
		backgroundWordTexts:
			background && transliteration.bg?.text
				? displayTrackTexts(background, piecedWords(alignedLine, "bg"), () => sourceWords("bg"), splitChar)
				: undefined,
	};
}

export { getLanguageDisplayLine, isLanguageTextVariant };
export type { LanguageDisplayLine, LanguageTextVariant };
