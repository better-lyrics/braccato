import { withAlignedWords } from "./language-align";
import { regroupedLanguages } from "./language-pieces";
import type { LyricLine } from "./line";
import { withManualBackgroundWords } from "./line-background";
import { type TrackField, fieldRole, fieldWords } from "./line-track";
import { withRoleWords } from "./line-track-writes";
import { mergedWord } from "./word-merge-run";
import { expandSelectionToGroupmates } from "./word-syllable-groups";
import type { WordTiming } from "./word-timing";

// -- Types --------------------------------------------------------------------

type ExplicitTarget = { lineId: string; field: TrackField; wordIndex: number };

// -- Helpers ------------------------------------------------------------------

// A field-targeted word write that keeps background provenance coherent: writing
// the backgroundWords track is a user edit, so it routes through the funnel and
// stamps source "manual". A main-words write carries no provenance.
function withFieldWords(line: LyricLine, field: TrackField, words: WordTiming[], splitChar: string): LyricLine {
	if (field === "backgroundWords") return withManualBackgroundWords(line, words, splitChar);
	return withRoleWords(line, "main", words);
}

function applyMergeSyllableGroup(
	lines: LyricLine[],
	lineId: string,
	field: TrackField,
	wordIndices: number[],
	splitChar: string,
): LyricLine[] | null {
	const target = lines.find((l) => l.id === lineId);
	if (!target) return null;
	const sourceWords = fieldWords(target, field);
	if (!sourceWords) return null;
	const sourceCount = sourceWords.length;
	const selected = new Set(wordIndices.filter((i) => i >= 0 && i < sourceCount));
	if (selected.size === 0) return null;

	let mutated = false;
	const newLines = lines.map((line) => {
		if (line.id !== lineId) return line;
		const aligned = withAlignedWords(line, splitChar);
		const lineWords = fieldWords(aligned, field);
		if (!lineWords) return line;

		const collapsed: WordTiming[] = [];
		let start = 0;
		let touched = false;
		for (let i = 0; i < lineWords.length; i++) {
			touched ||= selected.has(i);
			if (i + 1 < lineWords.length && lineWords[i].joinsNext) continue;
			if (touched && start < i) {
				collapsed.push(mergedWord(lineWords.slice(start, i + 1)));
			} else {
				for (let k = start; k <= i; k++) collapsed.push(lineWords[k]);
			}
			start = i + 1;
			touched = false;
		}
		if (collapsed.length === lineWords.length) return line;
		mutated = true;
		const languages = regroupedLanguages(line, aligned, fieldRole(field), lineWords, collapsed);
		return withFieldWords({ ...line, languages }, field, collapsed, splitChar);
	});
	if (!mutated) return null;
	return newLines;
}

interface ExplicitEdit {
	words?: number[];
	backgroundWords?: number[];
	source?: LyricLine;
}

function markField(line: LyricLine, field: TrackField, edit: ExplicitEdit, value: boolean, splitChar: string) {
	const indices = edit[field];
	if (!indices) return line;
	const words = fieldWords(edit.source ?? line, field);
	if (!words) return line;
	let current = line;
	let marked = words;
	for (const index of expandSelectionToGroupmates(words, indices)) {
		const word = words[index];
		if ((word.explicit === true) === value) continue;
		if (marked === words) marked = words.slice();
		else if (edit.source) {
			// On a duplicate id, each write can change the join to that line's own untimed tail.
			current = withFieldWords(current, field, marked, splitChar);
			marked = marked.slice();
		}
		if (value) marked[index] = { ...word, explicit: true };
		else {
			const { explicit: _explicit, ...rest } = word;
			marked[index] = rest;
		}
	}
	return marked === words ? line : withFieldWords(current, field, marked, splitChar);
}

function applyMarkWordsExplicit(
	lines: LyricLine[],
	targets: ExplicitTarget[],
	value: boolean,
	splitChar: string,
): LyricLine[] | null {
	if (targets.length === 0) return null;
	const edits = new Map<string, ExplicitEdit>();
	for (const { lineId, field, wordIndex } of targets) {
		let edit = edits.get(lineId);
		if (!edit) {
			edit = {};
			edits.set(lineId, edit);
		}
		edit[field] ??= [];
		edit[field].push(wordIndex);
	}

	let result: LyricLine[] | null = null;
	// Like an id lookup, the last occurrence supplies the words for every line with that id.
	for (let i = lines.length - 1; i >= 0; i--) {
		const line = lines[i];
		const edit = edits.get(line.id);
		if (!edit) continue;
		const main = markField(line, "words", edit, value, splitChar);
		const marked = markField(main, "backgroundWords", edit, value, splitChar);
		edit.source ??= line;
		if (marked === line) continue;
		result ??= lines.slice();
		result[i] = marked;
	}
	return result;
}

// -- Exports ------------------------------------------------------------------

export type { ExplicitTarget };
export { applyMarkWordsExplicit, applyMergeSyllableGroup, withFieldWords };
