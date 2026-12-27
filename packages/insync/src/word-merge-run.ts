import { splitTrailingWhitespace } from "./from-words";
import type { WordTiming } from "./word-timing";

// -- Types --------------------------------------------------------------------

interface IndexSpan {
	start: number;
	end: number;
}

// -- Functions ----------------------------------------------------------------

function mergeWordText(texts: string[]): string {
	return texts.map((text, index) => (index === texts.length - 1 ? text : text.trimEnd())).join("");
}

function runSpan(words: WordTiming[], indices: number[]): IndexSpan | null {
	if (indices.length < 2) return null;
	const start = Math.min(...indices);
	const end = Math.max(...indices);
	if (start < 0 || end >= words.length) return null;
	return { start, end };
}

function groupSpanAt(words: WordTiming[], index: number): IndexSpan | null {
	let start = Math.floor(index);
	let end = Math.ceil(index);
	// A point between syllables is in a run only when they are joined.
	if (start !== end && (end >= words.length || !words[start]?.joinsNext)) return null;
	while (start > 0 && words[start - 1].joinsNext) start--;
	while (end + 1 < words.length && words[end].joinsNext) end++;
	return start < end ? { start, end } : null;
}

function isPartialSyllableRun(words: WordTiming[], indices: number[]): boolean {
	const span = runSpan(words, indices);
	if (!span) return false;
	const group = groupSpanAt(words, span.start);
	if (!group || span.end > group.end) return false;
	return span.start > group.start || span.end < group.end;
}

function isWholeSyllableGroupRun(words: WordTiming[], indices: number[]): boolean {
	const span = runSpan(words, indices);
	if (!span) return false;
	const group = groupSpanAt(words, span.start);
	return group !== null && group.start === span.start && group.end === span.end;
}

// A merged run ends where its last word ended, so it joins the next word only when that one did. It keeps the
// first word's id, which is how the run's language pieces find it.
function mergedWord(run: WordTiming[]): WordTiming {
	const first = run[0];
	const last = run[run.length - 1];
	return {
		...first,
		...splitTrailingWhitespace(mergeWordText(run.map((word) => word.text + word.sep))),
		begin: first.begin,
		end: last.end,
		joinsNext: last.joinsNext,
	};
}

function mergeWordRun(words: WordTiming[], indices: number[]): WordTiming[] | null {
	const span = runSpan(words, indices);
	if (!span) return null;
	const first = groupSpanAt(words, span.start);
	// A selection inside one joined word merges just that selection. Going beyond it takes both edge groups whole.
	if (!first || span.end > first.end) {
		span.start = first?.start ?? span.start;
		span.end = groupSpanAt(words, span.end)?.end ?? span.end;
	}
	const run = words.slice(span.start, span.end + 1);
	return words.toSpliced(span.start, run.length, mergedWord(run));
}

// -- Exports ------------------------------------------------------------------

export { isPartialSyllableRun, isWholeSyllableGroupRun, mergeWordRun, mergeWordText, mergedWord };
