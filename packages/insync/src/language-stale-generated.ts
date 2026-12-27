import type { LanguageContentMeta } from "./language";
import { languageSourceFingerprint } from "./language-fingerprint";
import type { LyricLine } from "./line";
import { backgroundText, lineText } from "./line-text";

// -- Interfaces ---------------------------------------------------------------

interface StaleGeneratedLanguages {
	lineIds: string[];
	transliteration: boolean;
	translations: string[];
}

// -- Functions ----------------------------------------------------------------

// Lines are grouped by the exact tracks they hold, so a refresh never adds a track a line does not have.
function staleGeneratedLanguages(lines: readonly LyricLine[], splitChar: string): StaleGeneratedLanguages[] {
	const groups = new Map<string, StaleGeneratedLanguages>();
	for (const line of lines) {
		if (!line.languages) continue;
		const tracks = line.languages.translations;
		let fingerprint: string | undefined;
		const isStaleGenerated = (track: LanguageContentMeta | undefined) => {
			if (track?.origin !== "google") return false;
			fingerprint ??= languageSourceFingerprint(splitChar, lineText(line, splitChar), backgroundText(line, splitChar));
			return track.sourceFingerprint !== fingerprint;
		};
		const transliteration = isStaleGenerated(line.languages.transliteration);
		const translations = tracks ? Object.keys(tracks).filter((tag) => isStaleGenerated(tracks[tag])) : [];
		if (!transliteration && translations.length === 0) continue;
		translations.sort();
		const key = `${transliteration}\u0000${translations.join("\u0000")}`;
		const group = groups.get(key);
		if (group) group.lineIds.push(line.id);
		else groups.set(key, { lineIds: [line.id], transliteration, translations });
	}
	return [...groups.values()];
}

// -- Exports ------------------------------------------------------------------

export { staleGeneratedLanguages };
