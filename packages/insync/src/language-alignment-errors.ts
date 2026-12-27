import type { BackgroundLanguage, LanguageSide } from "./language";
import { validateTransliterationAlignment } from "./language-align";
import { lineTransliteration } from "./language-line-languages";
import type { LyricLine } from "./line";
import { backgroundText, lineText } from "./line-text";
import { roleWords } from "./line-track";
import { memoBySplitCharacter } from "./memo-by-identity";

type LanguageAlignmentErrorField = "transliteration" | "background-transliteration";

interface LanguageAlignmentError {
	field: LanguageAlignmentErrorField;
	message: string;
}

interface LanguageAlignmentErrorItem {
	lineId: string;
	lineIndex: number;
	text: string;
	errors: LanguageAlignmentError[];
}

function getLanguageAlignmentErrors(line: LyricLine, splitChar: string): LanguageAlignmentError[] {
	const errors: LanguageAlignmentError[] = [];
	const track = lineTransliteration(line);
	if (track == null) return errors;
	const check = (side: LanguageSide, text: string, reading: BackgroundLanguage) => {
		const message = validateTransliterationAlignment(text, reading.text ?? "", roleWords(line, side), reading.pieces);
		if (message) errors.push({ field: side === "main" ? "transliteration" : "background-transliteration", message });
	};
	check("main", lineText(line, splitChar), track.main);
	const background = backgroundText(line, splitChar);
	if (background && track.bg) check("bg", background, track.bg);
	return errors;
}

const cachedLanguageAlignmentErrors = memoBySplitCharacter(getLanguageAlignmentErrors);

function getLanguageAlignmentErrorItems(lines: LyricLine[], splitChar: string): LanguageAlignmentErrorItem[] {
	const items: LanguageAlignmentErrorItem[] = [];
	lines.forEach((line, lineIndex) => {
		const errors = cachedLanguageAlignmentErrors(line, splitChar);
		if (errors.length) items.push({ lineId: line.id, lineIndex, text: lineText(line, splitChar), errors });
	});
	return items;
}

export { getLanguageAlignmentErrorItems, getLanguageAlignmentErrors };
export type { LanguageAlignmentErrorField };
