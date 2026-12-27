import type { LanguagePieces, LanguageSide, LineLanguage } from "./language";
import { languageSourceFingerprint } from "./language-fingerprint";
import { lineTranslations, lineTransliteration, withLanguages } from "./language-line-languages";
import { withTrackPieces } from "./language-side-pieces";
import type { LyricLine } from "./line";
import { backgroundText, lineText } from "./line-text";
import { fieldRole } from "./line-track";
import { memoBySplitCharacter } from "./memo-by-identity";

type LanguageReviewReason = "source-changed" | "alignment";
type LanguageReviewTrack = ({ kind: "transliteration" } | { kind: "translation"; language: string }) & {
	reasons: LanguageReviewReason[];
};

function fingerprintOf(line: LyricLine, splitChar: string): string {
	return languageSourceFingerprint(splitChar, lineText(line, splitChar), backgroundText(line, splitChar));
}

function staleSide(track: LineLanguage, side: LanguageSide, fingerprint: string): boolean {
	const reading = track[side];
	return (
		!!reading?.text && track.sourceFingerprint !== fingerprint && reading.reviewedSourceFingerprint !== fingerprint
	);
}

function isTransliterationSourceStale(line: LyricLine, field: "words" | "backgroundWords", splitChar: string): boolean {
	const track = lineTransliteration(line);
	const side = fieldRole(field);
	return !!track?.[side]?.text && staleSide(track, side, fingerprintOf(line, splitChar));
}

function confirmTransliterationAlignment(
	line: LyricLine,
	field: "words" | "backgroundWords",
	splitChar: string,
): LineLanguage | undefined {
	const current = lineTransliteration(line);
	if (!current) return undefined;
	const fingerprint = fingerprintOf(line, splitChar);
	const side = fieldRole(field);
	const track: LineLanguage = {
		...current,
		[side]: { ...current[side], alignmentStatus: "confirmed", reviewedSourceFingerprint: fingerprint },
	};
	// The confirmed side now acknowledges this fingerprint. Only the opposite side can still be stale.
	if (staleSide(track, side === "main" ? "bg" : "main", fingerprint)) return track;
	return {
		...track,
		sourceFingerprint: fingerprint,
		stale: undefined,
		main: { ...track.main, reviewedSourceFingerprint: undefined },
		...(track.bg && { bg: { ...track.bg, reviewedSourceFingerprint: undefined } }),
	};
}

// One side's pieces saved and confirmed, as the Align dialog saves them.
function withConfirmedPieces(
	line: LyricLine,
	field: "words" | "backgroundWords",
	pieces: LanguagePieces | undefined,
	splitChar: string,
): Pick<LyricLine, "languages"> {
	const confirmed = confirmTransliterationAlignment(line, field, splitChar);
	return withLanguages(line, { transliteration: confirmed && withTrackPieces(confirmed, fieldRole(field), pieces) });
}

interface LanguageReviewItem {
	lineId: string;
	lineIndex: number;
	text: string;
	tracks: LanguageReviewTrack[];
}

function alignmentNeedsReview(track: LineLanguage | undefined, part: "main" | "background"): boolean {
	const status = part === "main" ? track?.main.alignmentStatus : track?.bg?.alignmentStatus;
	return status === "needs-review";
}

function getLanguageReviewTracks(line: LyricLine, splitChar: string): LanguageReviewTrack[] {
	const tracks: LanguageReviewTrack[] = [];
	const transliteration = lineTransliteration(line);
	const translations = lineTranslations(line);
	if (!transliteration && !translations) return tracks;
	const fingerprint = fingerprintOf(line, splitChar);
	if (transliteration) {
		const reasons: LanguageReviewReason[] = [];
		if (staleSide(transliteration, "main", fingerprint) || staleSide(transliteration, "bg", fingerprint)) {
			reasons.push("source-changed");
		}
		if (alignmentNeedsReview(transliteration, "main") || alignmentNeedsReview(transliteration, "background")) {
			reasons.push("alignment");
		}
		if (reasons.length > 0) tracks.push({ kind: "transliteration", reasons });
	}
	if (!translations) return tracks;
	for (const [language, translation] of Object.entries(translations)) {
		if (translation.sourceFingerprint !== fingerprint) {
			tracks.push({ kind: "translation", language, reasons: ["source-changed"] });
		}
	}

	return tracks;
}

const cachedLanguageReviewTracks = memoBySplitCharacter(getLanguageReviewTracks);

function getLanguageReviewItems(lines: LyricLine[], splitChar: string): LanguageReviewItem[] {
	const items: LanguageReviewItem[] = [];
	lines.forEach((line, lineIndex) => {
		const tracks = cachedLanguageReviewTracks(line, splitChar);
		if (tracks.length) items.push({ lineId: line.id, lineIndex, text: lineText(line, splitChar), tracks });
	});
	return items;
}

function languageLineAnchorId(lineId: string): string {
	return `language-line-${lineId}`;
}

export {
	alignmentNeedsReview,
	confirmTransliterationAlignment,
	getLanguageReviewItems,
	getLanguageReviewTracks,
	isTransliterationSourceStale,
	languageLineAnchorId,
	withConfirmedPieces,
};
export type { LanguageReviewTrack };
