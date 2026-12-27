import { formatTime } from "../format-time";
import type { Passthrough } from "../passthrough";
import { type XmlChild, escapeXmlText, writeXmlAttrs, writeXmlChild } from "../xml-node";

// -- Constants ----------------------------------------------------------------

// Ruby annotations, not part of the lyric a span spells.
const ANNOTATION_ELEMENTS: ReadonlySet<string> = new Set(["rt", "rp"]);

// -- Markup -------------------------------------------------------------------

const localName = (name: string) => name.slice(name.indexOf(":") + 1);

function markupText(markup: readonly XmlChild[], skipRuby: boolean): string {
	let text = "";
	for (const child of markup) {
		if ("text" in child) text += child.text;
		else if (!skipRuby || !ANNOTATION_ELEMENTS.has(localName(child.name))) text += markupText(child.children, skipRuby);
	}
	return text;
}

// The lyric text of a span's markup, without its ruby annotations.
function markupBaseText(markup: readonly XmlChild[]): string {
	return markupText(markup, true);
}

// Kept mixed content, such as a singer name holding an element, while the text it spells is still `text`.
function keptContent(text: string, markup: readonly XmlChild[] | undefined): string {
	return markup && markupText(markup, false) === text ? markup.map(writeXmlChild).join("") : escapeXmlText(text);
}

// Kept markup is written back while the syllable still spells it; an edited syllable writes its own text.
function spanContent(text: string, markup: readonly XmlChild[] | undefined): string {
	return markup && markupBaseText(markup).trim() === text ? markup.map(writeXmlChild).join("") : escapeXmlText(text);
}

// Kept markup that already ends in a space carries the separator itself.
function spanEndsInSpace(text: string, kept: Passthrough | undefined): boolean {
	if (!kept?.markup) return false;
	const base = markupBaseText(kept.markup);
	return base !== base.trimEnd() && base.trim() === text;
}

// -- Spans --------------------------------------------------------------------

function timedSpan(word: { begin: number; end: number; explicit?: true }, content: string, keptAttrs = ""): string {
	const explicitAttr = word.explicit ? ' composer:explicit="true"' : "";
	return `<span begin="${formatTime(word.begin)}" end="${formatTime(word.end)}"${explicitAttr}${keptAttrs}>${content}</span>`;
}

// `kept` is the syllable's own TTML data; spans written for other tracks, such as romanization, pass none.
function emitWordSpan(word: { begin: number; end: number; explicit?: true }, text: string, kept?: Passthrough): string {
	return timedSpan(word, spanContent(text, kept?.markup), kept?.attrs ? writeXmlAttrs(kept.attrs) : "");
}

// -- Exports ------------------------------------------------------------------

export { emitWordSpan, keptContent, markupBaseText, spanContent, spanEndsInSpace, timedSpan };
