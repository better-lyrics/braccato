import type { IdenticalMatchSource } from "../identical-word-matcher";
import type { LineLanguages } from "../language";
import { type TrackField, fieldWords } from "../line-track";
import {
	type ExplicitTarget,
	applyMarkWordsExplicit,
	applyMergeSyllableGroup,
	withFieldWords,
} from "../line-word-track-edits";
import { applySyllableSplitToLines } from "../word-identical-syllable-split";
import { closeIntraGroupGaps, expandSelectionToGroupmates } from "../word-syllable-groups";
import type { WordTiming } from "../word-timing";
import type { LyricCommand } from "./command";
import { type LyricRoot, type Outcome, applied, refused, withLines } from "./outcome";

// -- Types --------------------------------------------------------------------

type WordField = TrackField;

// What a word write carries besides the words: the readings regrouped with them.
interface WordWriteExtras {
	languages?: LineLanguages;
}

// -- Helpers ------------------------------------------------------------------

function editFieldWords(
	root: LyricRoot,
	lineId: string,
	field: WordField,
	splitChar: string,
	edit: (words: WordTiming[]) => WordTiming[],
): Outcome {
	const target = root.lines.find((line) => line.id === lineId);
	if (!target) return refused({ reason: "line-gone", lineId });
	const words = fieldWords(target, field);
	if (!words) return applied(root, []);
	const edited = edit(words);
	if (edited === words) return applied(root, []);
	return withLines(
		root,
		root.lines.map((line) => (line.id === lineId ? withFieldWords(line, field, edited, splitChar) : line)),
	);
}

function toggledExplicitWords(words: WordTiming[], wordIndices: readonly number[]): WordTiming[] {
	const expanded = expandSelectionToGroupmates(words, wordIndices.slice());
	if (expanded.length === 0) return words;
	const nextExplicit = !expanded.every((i) => words[i].explicit === true);
	const edited = words.slice();
	for (const i of expanded) {
		if (!Number.isInteger(i)) continue;
		if (nextExplicit) edited[i] = { ...words[i], explicit: true };
		else {
			const { explicit: _explicit, ...rest } = words[i];
			edited[i] = rest;
		}
	}
	return edited;
}

// -- Commands -----------------------------------------------------------------

function toggleWordExplicit(lineId: string, field: WordField, wordIndices: readonly number[]): LyricCommand {
	return {
		note: { command: "toggle explicit", args: [lineId, field, ...wordIndices] },
		copiesSharedTiming: true,
		run: (root, ctx) => {
			if (wordIndices.length === 0) return applied(root, []);
			return editFieldWords(root, lineId, field, ctx.splitChar, (words) => toggledExplicitWords(words, wordIndices));
		},
	};
}

function mergeSyllableGroup(lineId: string, field: WordField, wordIndices: number[]): LyricCommand {
	return {
		note: { command: "merge syllables", args: [lineId, field, ...wordIndices] },
		copiesSharedTiming: true,
		run: (root, ctx) => withLines(root, applyMergeSyllableGroup(root.lines, lineId, field, wordIndices, ctx.splitChar)),
	};
}

function snapSyllablesFlush(lineId: string, field: WordField): LyricCommand {
	return {
		note: { command: "snap syllables", args: [lineId, field] },
		copiesSharedTiming: true,
		run: (root, ctx) => editFieldWords(root, lineId, field, ctx.splitChar, closeIntraGroupGaps),
	};
}

function markWordsExplicit(targets: ExplicitTarget[], value: boolean): LyricCommand {
	return {
		note: { command: "mark explicit", args: [targets.length, value ? 1 : 0] },
		copiesSharedTiming: false,
		run: (root, ctx) => withLines(root, applyMarkWordsExplicit(root.lines, targets, value, ctx.splitChar)),
	};
}

function splitIdenticalSyllables({
	source,
	splitPoints,
	caseInsensitive,
}: {
	source: IdenticalMatchSource;
	splitPoints: number[];
	caseInsensitive: boolean;
}): LyricCommand {
	return {
		note: { command: "split identical", args: [source.lineId, source.type, source.wordIndex, ...splitPoints] },
		copiesSharedTiming: true,
		run: (root, ctx) => {
			if (splitPoints.length === 0) return applied(root, []);
			return withLines(
				root,
				applySyllableSplitToLines(root.lines, source, splitPoints, caseInsensitive, ctx.splitChar),
			);
		},
	};
}

// -- Exports ------------------------------------------------------------------

export type { WordWriteExtras };
export { markWordsExplicit, mergeSyllableGroup, snapSyllablesFlush, splitIdenticalSyllables, toggleWordExplicit };
