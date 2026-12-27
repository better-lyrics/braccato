import type { StyleWindow } from "./styleWindow.js";
import type { Token } from "./types.js";

export function splitLines(tokens: readonly Token[]): Token[][] {
	const lines: Token[][] = [];
	let line: Token[] = [];
	for (const token of tokens) {
		const { type, text } = token;
		let from = 0;
		for (let at = text.indexOf("\n"); at >= 0; at = text.indexOf("\n", from)) {
			line.push({ type, text: text.slice(from, at + 1) });
			lines.push(line);
			line = [];
			from = at + 1;
		}
		if (from < text.length) line.push(from === 0 ? token : { type, text: text.slice(from) });
	}
	if (line.length > 0) lines.push(line);
	return lines;
}

/** Reuse the surrounding lines only when the edit cannot change how any of them tokenize. */
export function editedLine(
	prev: string,
	next: string,
	line: readonly Token[],
	start: number,
	edit: number,
	window: StyleWindow,
): Token[] | undefined {
	const delta = next.length - prev.length;
	// TTML tags, comments and even attributes can span lines. Only change a value inside
	// one existing token. Whitespace alone may be an attribute separator, not sung text.
	let end = start;
	for (let i = 0; i < line.length && end <= edit; i++) {
		const { type, text } = line[i];
		const at = end;
		end += text.length;
		if (at < window.from || end > window.to || end < edit || end + delta <= at || text.includes("\n")) continue;
		const content = type === "bgText" || type === "meta" || (type === "text" && /\S/.test(text));
		if (!content && type !== "timestamp") continue;
		if (!next.endsWith(prev.slice(end))) continue;
		const value = next.slice(at, end + delta);
		if (content ? /[<\n]/.test(value) : !/^[\d:.hms]+$/.test(value)) continue;
		const changed = line.slice();
		changed[i] = { type, text: structuredClone(value) };
		return changed;
	}
}

export function lineText(tokens: readonly Token[]): string {
	let text = "";
	for (const token of tokens) text += token.text;
	return text;
}

export function sameRanges(a: readonly Token[], b: readonly Token[]): boolean {
	if (a === b) return true;
	if (a.length !== b.length) return false;
	for (let k = 0; k < a.length; k++) {
		const { type, text } = a[k];
		if (type !== b[k].type) return false;
		// StaticRanges survive edits at the same offsets. Trailing plain text has no range to move.
		if (text.length !== b[k].text.length) return type === "text" && k === a.length - 1;
	}
	return true;
}

export interface LineRange {
	start: number;
	prevEnd: number;
	nextEnd: number;
}

/** Items [start, prevEnd) of prev became items [start, nextEnd) of next; everything around them is unchanged. */
export function changedRange(prev: readonly string[], next: readonly string[]): LineRange {
	const shorter = Math.min(prev.length, next.length);
	let start = 0;
	while (start < shorter && prev[start] === next[start]) start++;
	let tail = 0;
	while (tail < shorter - start && prev[prev.length - 1 - tail] === next[next.length - 1 - tail]) tail++;
	return { start, prevEnd: prev.length - tail, nextEnd: next.length - tail };
}
