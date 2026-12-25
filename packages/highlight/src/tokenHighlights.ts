import type { Token, TokenType } from "./types.js";

const highlightName = (type: TokenType): string => `bh-${type}`;

export interface PaintedToken {
	type: TokenType;
	range: StaticRange;
}

export interface TokenPainter {
	/** Colours `text`. Ranges in `prev`, its colours so far, that still fit are kept, the rest are cleared. */
	paint(text: Text, tokens: readonly Token[], prev?: readonly PaintedToken[]): PaintedToken[];
	clear(painted: readonly PaintedToken[]): void;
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
	const highlightOf = (type: TokenType) => {
		const name = highlightName(type);
		const existing = registry.get(name);
		if (existing) return existing;
		const created = new Highlight();
		registry.set(name, created);
		return created;
	};
	const clear = (painted: readonly PaintedToken[]) => {
		for (const { type, range } of painted) {
			const name = highlightName(type);
			const highlight = registry.get(name);
			if (!highlight) continue;
			highlight.delete(range);
			if (highlight.size === 0) registry.delete(name);
		}
	};
	return {
		clear,
		paint(text, tokens, prev = []) {
			const painted: PaintedToken[] = [];
			let keeping = true;
			let at = 0;
			for (const { type, text: chunk } of tokens) {
				const end = at + chunk.length;
				if (type !== "text") {
					const old = keeping ? prev[painted.length] : undefined;
					if (old?.type === type && old.range.startOffset === at && old.range.endOffset === end) painted.push(old);
					else {
						// StaticRange offsets are fixed, so everything after an edit that moves text needs new ranges.
						if (keeping) clear(prev.slice(painted.length));
						keeping = false;
						const range = new StaticRange({
							startContainer: text,
							startOffset: at,
							endContainer: text,
							endOffset: end,
						});
						highlightOf(type).add(range);
						painted.push({ type, range });
					}
				}
				at = end;
			}
			if (keeping) clear(prev.slice(painted.length));
			return painted;
		},
	};
}
