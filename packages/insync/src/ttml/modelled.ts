import { memoByIdentity } from "../memo-by-identity";
import { COMPOSER_NAMESPACES } from "./composer-namespace";
import type { XmlReadAttr, XmlReadDocument, XmlReadElement, XmlReadNode } from "./xml-read-tree";

// -- Types --------------------------------------------------------------------

// The TTML nodes whose unmodelled attributes and children Composer keeps.
type TtmlNode =
	| "tt"
	| "head"
	| "metadata"
	| "iTunesMetadata"
	| "agent"
	| "agentName"
	| "body"
	| "div"
	| "p"
	| "background"
	| "syllable";

// -- Constants ----------------------------------------------------------------

const ITUNES_NS = "http://music.apple.com/lyric-ttml-internal";
const TTM_NS = "http://www.w3.org/ns/ttml#metadata";
const XML_NS = "http://www.w3.org/XML/1998/namespace";
const UNBOUND_NAMESPACE_PREFIX = "urn:composer:unbound:";

// The prefixes Composer declares on every export.
const COMPOSER_WRITTEN_PREFIXES = ["ttm", "ttp", "itunes", "composer"];

// Attributes Composer reads or writes, by qualified name.
const MODELLED_ATTRIBUTES: Readonly<Record<TtmlNode, ReadonlySet<string>>> = {
	tt: new Set([
		"xmlns",
		...COMPOSER_WRITTEN_PREFIXES.map((prefix) => `xmlns:${prefix}`),
		"ttp:timeBase",
		"xml:lang",
		"itunes:timing",
		"composer:timing",
	]),
	head: new Set(),
	metadata: new Set(),
	iTunesMetadata: new Set(["xmlns"]),
	agent: new Set(["xml:id", "type"]),
	agentName: new Set(),
	body: new Set(["dur"]),
	div: new Set(["begin", "end", "itunes:songPart"]),
	p: new Set(["begin", "end", "itunes:key", "ttm:agent"]),
	background: new Set(["ttm:role", "begin", "end"]),
	syllable: new Set(["begin", "end"]),
};

const EXPLICIT_FLAG_NAMES: ReadonlySet<string> = new Set(["explicit", "obscene"]);
const METADATA_ELEMENTS: ReadonlySet<string> = new Set(["ttm:title", "title", "ttm:agent", "amll:meta"]);
const ITUNES_METADATA_ELEMENTS: ReadonlySet<string> = new Set(["translations", "transliterations"]);
const LYRIC_ROLES: ReadonlySet<string> = new Set(["x-bg", "x-translation", "x-roman"]);

// -- Helpers ------------------------------------------------------------------

const isComposerNamespace = (uri: string | null) => uri !== null && COMPOSER_NAMESPACES.includes(uri);

const inComposerNamespace = (node: XmlReadAttr | XmlReadElement) =>
	isComposerNamespace(node.namespaceURI) || node.prefix === "composer";

// Any `key` on a line, such as lrc.red's `lrc:key`. A line has one key, so all of them are read and none is kept.
const isLineKeyName = (name: string) => !name.startsWith("xmlns:") && (name === "key" || name.endsWith(":key"));

// A line's key: its `itunes:key`, else a key from another namespace.
function paragraphKey(paragraph: XmlReadElement): string | null {
	return (
		paragraph.getAttribute("itunes:key") ??
		paragraph.getAttributeNS(ITUNES_NS, "key") ??
		paragraph.attributes.find((attr) => isLineKeyName(attr.name))?.value ??
		null
	);
}

function elementRole(element: XmlReadElement): string | null {
	return element.getAttribute("ttm:role") || element.getAttributeNS(TTM_NS, "role");
}

const ownLanguage = (element: XmlReadElement) =>
	element.getAttribute("xml:lang") || element.getAttributeNS(XML_NS, "lang") || "";

function hasTimedText(element: XmlReadElement): boolean {
	return element.hasAttribute("begin") && element.textContent.trim() !== "";
}

// A span the reader takes as a timed syllable of its parent.
function isTimedWordSpan(element: XmlReadElement): boolean {
	return isLyricTextElement(element) && !LYRIC_ROLES.has(elementRole(element) ?? "") && hasTimedText(element);
}

// An element whose text a line without timed syllables reads as lyric text.
function isLyricTextElement(element: XmlReadElement): boolean {
	return element.tagName.toLowerCase() === "span";
}

// Sections, their anchors and their kept data all use the same paragraphs in document order.
const sectionParagraphs = (section: XmlReadElement): readonly XmlReadElement[] => section.getElementsByTagName("p");

// A section the reader takes lines from, or one with nothing to keep.
function isLyricSection(element: XmlReadElement): boolean {
	if (element.tagName !== "div") return false;
	if (sectionParagraphs(element).length > 0) return true;
	return element.attributes.length === 0 && element.children.length === 0;
}

// The children after a container's last timed span: the untimed rest of a partly synced track.
function untimedRestNodes(container: XmlReadElement): readonly XmlReadNode[] {
	const nodes = container.childNodes;
	return nodes.slice(nodes.findLastIndex((node) => node.kind === "element" && isTimedWordSpan(node)) + 1);
}

// The document's paragraphs and metadata can occur anywhere. Read both in document order in one pass.
function collectElements(doc: XmlReadDocument) {
	const root = doc.documentElement;
	const paragraphs = root.tagName === "p" ? [root] : [];
	const metadataNames = ["title", "meta", "group", "agent", "iTunesMetadata"];
	const candidates = root.descendants(
		(el) => {
			if (el.tagName === "p") paragraphs.push(el);
			return metadataNames.includes(el.localName) || el.hasAttribute("type");
		},
		[root],
	);
	const iTunesMetadata =
		candidates.find((el) => el.tagName === "iTunesMetadata") ??
		candidates.find((el) => el.localName === "iTunesMetadata" && el.namespaceURI === ITUNES_NS);
	return { paragraphs, candidates, iTunesMetadata } as const;
}

// A parser owns its tree until it returns. Public helpers may receive a tree edited between calls.
const reading = new WeakMap<XmlReadDocument, ReturnType<typeof collectElements>>();

function withTtmlIndex<T>(doc: XmlReadDocument, read: () => T): T {
	reading.set(doc, collectElements(doc));
	try {
		return read();
	} finally {
		reading.delete(doc);
	}
}

function ttmlElements(doc: XmlReadDocument) {
	return reading.get(doc) ?? collectElements(doc);
}

// -- Inline alternates ---------------------------------------------------------

// A romanization's own language; a translation's own or the nearest one around it.
function inlineLanguage(span: XmlReadElement): string {
	if (elementRole(span) === "x-roman") return ownLanguage(span) || "und-Latn";
	for (let at: XmlReadElement | null = span; at; at = at.parentElement) {
		const language = ownLanguage(at);
		if (language) return language;
	}
	return "und";
}

const isRoman = (element: XmlReadElement) => elementRole(element) === "x-roman";

function paragraphOf(container: XmlReadElement): XmlReadElement | null {
	let at: XmlReadElement | null = container;
	while (at && at.tagName !== "p") at = at.parentElement;
	return at;
}

// A paragraph or alternate takes the first x-bg span in document order.
const backgroundOf = (container: XmlReadElement) =>
	container.getElementsByTagName("span").find((span) => elementRole(span) === "x-bg");

const childrenNamed = (parent: XmlReadElement | undefined, localName: string) =>
	parent ? parent.children.filter((child) => child.localName === localName) : [];

// Each line key's romanization language in the `<head>`; the last entry for a key wins, as the head reader reads it.
const headRomanLanguages = memoByIdentity(({ iTunesMetadata }: ReturnType<typeof collectElements>) => {
	const languages = new Map<string, string>();
	const transliterations = iTunesMetadata?.children.find((child) => child.localName === "transliterations");
	for (const container of childrenNamed(transliterations, "transliteration")) {
		const language = ownLanguage(container) || "und-Latn";
		for (const text of childrenNamed(container, "text")) {
			const key = text.getAttribute("for");
			if (key) languages.set(key, language);
		}
	}
	return languages;
});

// A line's one romanization language: its `<head>` entry's, else that of its first inline romanization.
function romanLanguageOf(paragraph: XmlReadElement): string | undefined {
	const key = paragraphKey(paragraph);
	const head = key ? headRomanLanguages(ttmlElements(paragraph.ownerDocument)).get(key) : undefined;
	if (head !== undefined) return head;
	const firstInline = paragraph.children.find(isRoman) ?? backgroundOf(paragraph)?.children.find(isRoman);
	return firstInline && inlineLanguage(firstInline);
}

// The inline translations and romanization of a `<p>` or its x-bg container the reader takes, with their language:
// the first translation of each language, and the first romanization in the line's one romanization language. The
// rest are kept as they are.
function readInlineAlternates(container: XmlReadElement): ReadonlyMap<XmlReadElement, string> {
	const read = new Map<XmlReadElement, string>();
	const translated = new Set<string>();
	const romans: XmlReadElement[] = [];
	for (const span of container.children) {
		const role = elementRole(span);
		if (role === "x-roman") romans.push(span);
		if (role !== "x-translation") continue;
		const language = inlineLanguage(span);
		if (translated.has(language)) continue;
		translated.add(language);
		read.set(span, language);
	}
	if (romans.length === 0) return read;
	const paragraph = paragraphOf(container);
	const romanLanguage = paragraph ? romanLanguageOf(paragraph) : undefined;
	const roman = romans.find((span) => inlineLanguage(span) === romanLanguage);
	if (roman && romanLanguage) read.set(roman, romanLanguage);
	return read;
}

// -- Functions ----------------------------------------------------------------

function isModelledAttribute(node: TtmlNode, attr: XmlReadAttr): boolean {
	if (MODELLED_ATTRIBUTES[node].has(attr.name) || inComposerNamespace(attr)) return true;
	if (attr.prefix === "xmlns")
		return isComposerNamespace(attr.value) || attr.value.startsWith(UNBOUND_NAMESPACE_PREFIX);
	if (node === "syllable") return EXPLICIT_FLAG_NAMES.has(attr.localName.toLowerCase());
	if (node === "p") return isLineKeyName(attr.name);
	if (node === "div") return attr.namespaceURI === ITUNES_NS && attr.localName === "songPart";
	return false;
}

// Only the first metadata block is written. A timed track also reads its remaining untimed spans.
function modelledChildTest(node: TtmlNode, parent: XmlReadElement): (child: XmlReadElement) => boolean {
	const metadata = node === "head" && parent.children.find((child) => child.tagName === "metadata");
	const inLine = node === "p" || node === "background";
	const untimedRest = inLine && parent.children.some(isTimedWordSpan) ? new Set(untimedRestNodes(parent)) : null;
	let alternates: ReadonlyMap<XmlReadElement, string> | undefined;
	return (child) => {
		if (inComposerNamespace(child)) return true;
		switch (node) {
			case "tt":
				return child.tagName === "head" || child.tagName === "body";
			case "head":
				return child === metadata;
			case "metadata":
				return METADATA_ELEMENTS.has(child.tagName) || child.localName === "iTunesMetadata";
			case "iTunesMetadata":
				return ITUNES_METADATA_ELEMENTS.has(child.localName);
			case "agent":
				return child.tagName === "ttm:name";
			case "body":
			case "div":
				return isLyricSection(child) || child.tagName === "p";
			case "p":
			case "background": {
				const role = elementRole(child);
				if (role === "x-bg") return true;
				if (LYRIC_ROLES.has(role ?? "")) {
					alternates ??= readInlineAlternates(parent);
					return alternates.has(child);
				}
				return isLyricTextElement(child) && (!untimedRest || untimedRest.has(child) || hasTimedText(child));
			}
			default:
				return false;
		}
	};
}

// -- Exports ------------------------------------------------------------------

export type { TtmlNode };
export {
	withTtmlIndex,
	backgroundOf,
	COMPOSER_WRITTEN_PREFIXES,
	elementRole,
	ITUNES_NS,
	isLyricTextElement,
	isModelledAttribute,
	isTimedWordSpan,
	isLineKeyName,
	LYRIC_ROLES,
	modelledChildTest,
	paragraphKey,
	untimedRestNodes,
	ownLanguage,
	readInlineAlternates,
	sectionParagraphs,
	ttmlElements,
	UNBOUND_NAMESPACE_PREFIX,
};
