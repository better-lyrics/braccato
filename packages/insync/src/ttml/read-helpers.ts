import { type SpacedWord, wordsFromSpaced } from "../word-spaced-words";
import type { WordTiming } from "../word-timing";
import { LYRIC_ROLES, UNBOUND_NAMESPACE_PREFIX, elementRole, isLyricTextElement } from "./modelled";
import { syllableCapture } from "./passthrough-read";
import { parseTtmlTimestamp } from "./timestamp";
import { type XmlReadResult, readXmlDocument } from "./xml-read";
import type { XmlReadElement } from "./xml-read-tree";

// -- Constants ----------------------------------------------------------------

const ELEMENT_PREFIX_REGEX = /<\/?([A-Za-z][\w.-]*):/g;
const ATTRIBUTE_PREFIX_REGEX = /\s([A-Za-z][\w.-]*):[\w.-]+\s*=/g;
const DECLARED_PREFIX_REGEX = /xmlns:([A-Za-z][\w.-]*)\s*=/g;
const ROOT_TT_TAG_REGEX = /<tt\b[^>]*>/;

// -- Helpers ------------------------------------------------------------------

function declareMissingNamespaces(content: string): string {
	const rootMatch = content.match(ROOT_TT_TAG_REGEX);
	if (!rootMatch) return content;

	const rootTag = rootMatch[0];
	const declared = new Set<string>(["xml", "xmlns"]);
	for (const match of rootTag.matchAll(DECLARED_PREFIX_REGEX)) {
		declared.add(match[1]);
	}

	let additions = "";
	for (const pattern of [ELEMENT_PREFIX_REGEX, ATTRIBUTE_PREFIX_REGEX]) {
		for (const [, prefix] of content.matchAll(pattern)) {
			if (declared.has(prefix)) continue;
			declared.add(prefix);
			additions += ` xmlns:${prefix}="${UNBOUND_NAMESPACE_PREFIX}${prefix}"`;
		}
	}
	if (!additions) return content;
	return content.replace(rootTag, `${rootTag.slice(0, -1)}${additions}>`);
}

// The document the reader reads; one pasted with JSON escapes is unescaped only when it does not parse as written.
function parseTtmlDocument(content: string): XmlReadResult {
	const asWritten = readXmlDocument(declareMissingNamespaces(content));
	if (asWritten.ok) return asWritten;
	const unescaped = content.replace(/\\"/g, '"').replace(/\\n/g, "\n");
	return unescaped === content ? asWritten : readXmlDocument(declareMissingNamespaces(unescaped));
}

function readExplicitFlag(el: XmlReadElement): boolean {
	for (const attr of el.attributes) {
		const local = (attr.localName ?? attr.name).toLowerCase();
		if (local === "explicit" || local === "obscene") {
			const raw = (attr.value ?? "").trim().toLowerCase();
			return raw === "" || raw === "true" || raw === "1" || raw === "yes";
		}
	}
	return false;
}

function extractTimedWords(parent: XmlReadElement, excludeContainer?: XmlReadElement | null): WordTiming[] {
	const words: SpacedWord[] = [];
	let lastEnd = "";
	let lastEndTime = 0;

	for (const node of parent.childNodes) {
		if (node.kind === "text") {
			const last = words[words.length - 1];
			if (last && /\s/.test(node.text) && !last.text.endsWith(" ")) last.text += " ";
			continue;
		}
		if (node.kind !== "element" || !isLyricTextElement(node)) continue;
		if (LYRIC_ROLES.has(elementRole(node) ?? "") || excludeContainer?.contains(node)) continue;

		const start = node.getAttribute("begin");
		if (start === null) continue;
		const begin = start === lastEnd ? lastEndTime : parseTtmlTimestamp(start);
		lastEnd = node.getAttribute("end") ?? "";
		lastEndTime = parseTtmlTimestamp(lastEnd);
		const { text, passthrough } = syllableCapture(node);
		if (!text.trim()) continue;

		const word: SpacedWord = { text, begin, end: lastEndTime, ...(passthrough && { passthrough }) };
		if (readExplicitFlag(node)) word.explicit = true;
		words.push(word);
	}

	return wordsFromSpaced(words);
}

// -- Exports ------------------------------------------------------------------

export { extractTimedWords, parseTtmlDocument, ROOT_TT_TAG_REGEX };
