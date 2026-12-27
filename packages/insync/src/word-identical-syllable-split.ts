import { type IdenticalMatchSource, findIdenticalWords } from "./identical-word-matcher";
import { withKeptSyllablePieces } from "./language-pieces";
import type { LyricLine } from "./line";
import { withManualBackgroundWords } from "./line-background";
import { roleWords, trackWords } from "./line-track";
import { withRoleWords } from "./line-track-writes";
import { splitWordIntoSyllables } from "./single-word-syllable-split";
import type { WordTiming } from "./word-timing";

// -- Types --------------------------------------------------------------------

interface SplitTarget extends IdenticalMatchSource {
	word: WordTiming;
}

// -- Helpers ------------------------------------------------------------------

function applyTargetsToLine(
	line: LyricLine,
	targets: SplitTarget[],
	splitPoints: number[],
	splitChar: string,
): LyricLine {
	const originalMain = roleWords(line, "main");
	const originalBg = roleWords(line, "bg");
	let mainWords: WordTiming[] | undefined;
	let bgWords: WordTiming[] | undefined;

	// Work backwards in each track so earlier split points keep their original index.
	if (targets.length > 1) targets.sort((a, b) => b.wordIndex - a.wordIndex);
	for (const { word, type, wordIndex } of targets) {
		const replacement = splitWordIntoSyllables({ word, splitPoints });
		if (type === "word" && originalMain) {
			mainWords ??= originalMain.slice();
			mainWords.splice(wordIndex, 1, ...replacement);
		} else if (type === "bg" && originalBg) {
			bgWords ??= originalBg.slice();
			bgWords.splice(wordIndex, 1, ...replacement);
		}
	}

	const withMain = mainWords ? withRoleWords(line, "main", mainWords) : line;
	const edited = bgWords ? withManualBackgroundWords(withMain, bgWords, splitChar) : withMain;
	if (!line.languages) return edited;
	const mainLanguages =
		mainWords && originalMain
			? { ...line, languages: withKeptSyllablePieces(line, "main", originalMain, mainWords) }
			: line;
	const languages =
		bgWords && originalBg ? withKeptSyllablePieces(mainLanguages, "bg", originalBg, bgWords) : mainLanguages.languages;
	return languages !== line.languages ? { ...edited, languages } : edited;
}

function findSourceTarget(lines: LyricLine[], source: IdenticalMatchSource): SplitTarget | null {
	const sourceLine = lines.find((line) => line.id === source.lineId);
	if (!sourceLine) return null;
	const track = trackWords(sourceLine, source.type);
	const word = track?.[source.wordIndex];
	if (!word) return null;
	return { lineId: source.lineId, wordIndex: source.wordIndex, type: source.type, word };
}

function applySyllableSplitToLines(
	lines: LyricLine[],
	source: IdenticalMatchSource,
	splitPoints: number[],
	caseInsensitive: boolean,
	splitChar: string,
): LyricLine[] {
	const sourceTarget = findSourceTarget(lines, source);
	if (!sourceTarget) return lines;

	const matches = findIdenticalWords(lines, source, {
		caseInsensitive,
		excludeSource: true,
		splitPoints,
	});

	const targetsByLine = new Map<string, SplitTarget[]>();
	targetsByLine.set(source.lineId, [sourceTarget]);
	for (const match of matches) {
		const existing = targetsByLine.get(match.lineId);
		if (existing) existing.push(match);
		else targetsByLine.set(match.lineId, [match]);
	}

	return lines.map((line) => {
		const targets = targetsByLine.get(line.id);
		if (!targets) return line;
		return applyTargetsToLine(line, targets, splitPoints, splitChar);
	});
}

// -- Exports ------------------------------------------------------------------

export { applySyllableSplitToLines };
