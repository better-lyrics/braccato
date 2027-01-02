import { lineText } from "./lines.js";
import { pushToken } from "./tokenize.js";
import type { Token } from "./types.js";

/** Source offsets [from, to) whose tokens render styled; everything else renders as plain text. */
export interface StyleWindow {
	from: number;
	to: number;
}

export const EVERYTHING: StyleWindow = { from: 0, to: Number.POSITIVE_INFINITY };
export const NOTHING: StyleWindow = { from: 0, to: 0 };

export function projectLine(
	tokens: readonly Token[],
	lineStart: number,
	window: StyleWindow,
	text = lineText(tokens),
): readonly Token[] {
	const from = window.from - lineStart;
	const to = window.to - lineStart;
	if (!tokens.length || (from <= 0 && to >= text.length)) return tokens;
	if (to <= 0 || from >= text.length) return [{ type: "text", text }];
	// One slice per unstyled side avoids joining thousands of pieces of a minified document.
	const out: Token[] = [];
	let i = 0;
	let at = 0;
	while (i < tokens.length && at + tokens[i].text.length <= from) at += tokens[i++].text.length;
	pushToken(out, "text", text.slice(0, at));
	while (i < tokens.length && at < to) {
		const token = tokens[i++];
		pushToken(out, token.type, token.text);
		at += token.text.length;
	}
	pushToken(out, "text", text.slice(at));
	return out;
}

const PREFIX_BLOCK = 1024;

export function firstChange(prev: string, next: string): number {
	const shorter = Math.min(prev.length, next.length);
	let edit = 0;
	while (
		edit + PREFIX_BLOCK <= shorter &&
		prev.slice(edit, edit + PREFIX_BLOCK) === next.slice(edit, edit + PREFIX_BLOCK)
	)
		edit += PREFIX_BLOCK;
	while (edit < shorter && prev.charCodeAt(edit) === next.charCodeAt(edit)) edit++;
	return edit;
}

export function shiftWindow(
	window: StyleWindow,
	prev: string,
	next: string,
	edit = firstChange(prev, next),
): StyleWindow {
	const delta = next.length - prev.length;
	const shift = (bound: number) => (bound > edit ? Math.max(edit, bound + delta) : bound);
	return { from: shift(window.from), to: window.to === prev.length ? next.length : shift(window.to) };
}

// -- Measuring --------------------------

export interface RenderedLines {
	layer: HTMLElement;
	rows: readonly { element: HTMLElement; node: Text }[];
	starts: readonly number[];
	length: number;
}

export function firstIndex(count: number, passes: (index: number) => boolean): number {
	let lo = 0;
	let hi = count;
	while (lo < hi) {
		const mid = (lo + hi) >> 1;
		if (passes(mid)) hi = mid;
		else lo = mid + 1;
	}
	return lo;
}

/** The first source offset, within the line laid out across y, whose box reaches below y ("bottom") or starts at or below it ("top"). */
function offsetAtY(rendered: RenderedLines, range: Range, y: number, edge: "bottom" | "top"): number {
	const { rows, starts, length } = rendered;
	const passes = (box: DOMRect) => (edge === "bottom" ? box.bottom > y : box.top >= y);
	const line = firstIndex(rows.length, (k) => rows[k].element.getBoundingClientRect().bottom > y);
	if (line === rows.length) return length;
	const text = rows[line].node;
	const chars = text.data.endsWith("\n") ? text.data.length - 1 : text.data.length;
	return (
		starts[line] +
		firstIndex(chars, (k) => {
			const low = text.data.charCodeAt(k) >= 0xdc00 && text.data.charCodeAt(k) <= 0xdfff;
			range.setStart(text, low ? k - 1 : k);
			range.setEnd(text, k + 1);
			return passes(range.getBoundingClientRect());
		})
	);
}

/** The source offsets laid out within `margin` layer heights above and below the layer's visible box. */
export function visibleWindow(rendered: RenderedLines, margin: number): StyleWindow {
	const { layer } = rendered;
	const height = layer.clientHeight;
	if (!height) return EVERYTHING;
	if (rendered.rows.length === 0) return NOTHING;
	const top = layer.getBoundingClientRect().top + layer.clientTop;
	const range = layer.ownerDocument.createRange();
	return {
		from: offsetAtY(rendered, range, top - height * margin, "bottom"),
		to: offsetAtY(rendered, range, top + height * (1 + margin), "top"),
	};
}
