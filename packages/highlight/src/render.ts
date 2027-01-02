import { detectFormat } from "@braccato/parsers/format";
import { prettyTtml } from "./pretty.js";
import { tokenize } from "./tokenize.js";
import type { LyricFormat } from "./types.js";

export interface HighlightOptions {
	format?: LyricFormat;
	/** Break minified TTML into lines. Display only: the text no longer matches the source. */
	pretty?: boolean;
}

export function highlightInto(el: HTMLElement, src: string, options: HighlightOptions = {}): LyricFormat {
	const format = options.format ?? detectFormat(src);
	const source = options.pretty && format === "ttml" ? prettyTtml(src) : src;
	el.classList.add("bh");
	const doc = el.ownerDocument;
	const fragment = doc.createDocumentFragment();
	for (const { type, text } of tokenize(source, format)) {
		if (type === "text") {
			fragment.appendChild(doc.createTextNode(text));
		} else {
			const span = doc.createElement("span");
			span.className = `bh-${type}`;
			span.textContent = text;
			fragment.appendChild(span);
		}
	}
	el.replaceChildren(fragment);
	return format;
}
