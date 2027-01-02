import type { Token, TokenType } from "./types.js";

export type PaintedLine = Map<TokenType, StaticRange[]> | undefined;

export interface TokenPainter {
	paint(text: Text, tokens: readonly Token[]): PaintedLine;
	clear(painted: PaintedLine): void;
	flush(): void;
}

type HighlightWindow = Window & {
	Highlight?: typeof Highlight;
	StaticRange?: typeof StaticRange;
	CSS?: { highlights?: HighlightRegistry };
};

/** Null without the CSS Custom Highlight API; the layer then shows plain text, still aligned with the textarea. */
export function tokenPainter(view: Window): TokenPainter | null {
	const { Highlight, StaticRange, CSS } = view as HighlightWindow;
	const registry = CSS?.highlights;
	if (!Highlight || !StaticRange || !registry) return null;
	// Retire a whole window together. A cleared line gives up its arrays, so the first
	// discarded row can collect the rest without copying a compact document's ranges.
	const removed = new Map<TokenType, StaticRange[]>();
	const flush = () => {
		for (const [type, ranges] of removed) {
			const name = `bh-${type}`;
			const highlight = registry.get(name);
			if (!highlight) continue;
			// Individual removals are quadratic in Gecko. For large edits rebuild the
			// shared set in place, keeping the order and identity of surviving ranges.
			if (highlight.size === ranges.length && ranges.every((range) => highlight.has(range))) highlight.clear();
			else if (ranges.length * 4 >= highlight.size) {
				const drop = new Set(ranges);
				const keep = [...highlight].filter((range) => !drop.has(range));
				highlight.clear();
				for (const range of keep) highlight.add(range);
			} else for (const range of ranges) highlight.delete(range);
			if (highlight.size === 0) registry.delete(name);
		}
		removed.clear();
	};
	return {
		flush,
		paint(text, tokens) {
			let painted: PaintedLine;
			let at = 0;
			for (const { type, text: chunk } of tokens) {
				const end = at + chunk.length;
				if (type !== "text") {
					const range = new StaticRange({ startContainer: text, startOffset: at, endContainer: text, endOffset: end });
					painted ??= new Map();
					const ranges = painted.get(type);
					if (ranges) ranges.push(range);
					else painted.set(type, [range]);
				}
				at = end;
			}
			if (!painted) return;
			flush();
			for (const [type, ranges] of painted) {
				const name = `bh-${type}`;
				const existing = registry.get(name);
				const highlight = existing ?? new Highlight();
				for (const range of ranges) highlight.add(range);
				if (!existing) registry.set(name, highlight);
			}
			return painted;
		},
		clear(painted) {
			if (!painted) return;
			for (const [type, ranges] of painted) {
				const existing = removed.get(type);
				if (!existing) removed.set(type, ranges);
				else for (const range of ranges) existing.push(range);
			}
		},
	};
}
