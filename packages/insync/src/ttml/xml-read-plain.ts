import {
	BASE_SCOPE,
	Entities,
	NotWellFormed,
	type Scope,
	decodeReferences,
	decodedAttr,
	elementWith,
	scopeOf,
} from "./xml-read-parts";
import { XmlReadDocument, type XmlReadElement } from "./xml-read-tree";

// -- Constants ----------------------------------------------------------------

// Plain XML, as nearly every TTML file is: ASCII names, quoted attributes, elements and text. Each sticky pattern
// takes less than the parser does, never more.
const PLAIN_DECLARATION = /<\?xml(?: (?:version|encoding|standalone)="[\w.-]*")+ ?\?>/y;
const PLAIN_OPEN = /<([A-Za-z_][\w.-]*(?::[A-Za-z_][\w.-]*)?)/y;
const PLAIN_ATTRIBUTE = /[ \t\n]+([A-Za-z_][\w.-]*(?::[A-Za-z_][\w.-]*)?)=(?:"([^"<]*)"|'([^'<]*)')/y;
const PLAIN_OPEN_END = /[ \t\n]*(\/?)>/y;
const PLAIN_LAYOUT = /^[ \t\n]*$/;
// Names of `Object.prototype`, which the parser refuses or renames.
const RESERVED_NAME = /^(?:__.*__|constructor|prototype|hasOwnProperty|toString|valueOf)$/;
// The parser stops at 100 open elements.
const PLAIN_DEPTH = 90;

// -- Plain documents ----------------------------------------------------------

function matchAt(pattern: RegExp, source: string, at: number): RegExpExecArray | null {
	pattern.lastIndex = at;
	return pattern.exec(source);
}

// The root of a plain document, read in one pass; null for anything else, well-formed or not, which the parser reads.
function readPlainRoot(source: string): XmlReadElement | null {
	const entities = new Entities();
	const open: { element: XmlReadElement; scope: Scope }[] = [];
	let root: XmlReadElement | null = null;
	let at = matchAt(PLAIN_DECLARATION, source, 0) ? PLAIN_DECLARATION.lastIndex : 0;
	while (at < source.length) {
		const parent = open.at(-1);
		const tag = source.indexOf("<", at);
		const raw = source.slice(at, tag === -1 ? source.length : tag);
		if (!parent) {
			if (!PLAIN_LAYOUT.test(raw)) return null;
			if (tag === -1) break;
		} else if (raw !== "") {
			if (raw.includes("]]>")) return null;
			parent.element.childNodes.push({ kind: "text", text: decodeReferences(raw, entities) });
		}
		if (tag === -1) return null;
		if (source.startsWith("/", tag + 1)) {
			const name = parent?.element.tagName;
			if (!name || !source.startsWith(`${name}>`, tag + 2)) return null;
			open.pop();
			at = tag + name.length + 3;
			continue;
		}
		const name = matchAt(PLAIN_OPEN, source, tag)?.[1];
		if (!name || RESERVED_NAME.test(name) || (!parent && root) || open.length === PLAIN_DEPTH) return null;
		at = PLAIN_OPEN.lastIndex;
		const attrs: [string, string][] = [];
		for (let attr = matchAt(PLAIN_ATTRIBUTE, source, at); attr; attr = matchAt(PLAIN_ATTRIBUTE, source, at)) {
			const attrName = attr[1];
			if (RESERVED_NAME.test(attrName) || attrs.some(([other]) => other === attrName)) return null;
			attrs.push(decodedAttr([attrName, attr[2] ?? attr[3]], entities));
			at = PLAIN_ATTRIBUTE.lastIndex;
		}
		const end = matchAt(PLAIN_OPEN_END, source, at);
		if (!end) return null;
		at = PLAIN_OPEN_END.lastIndex;
		const scope = scopeOf(attrs, parent?.scope ?? BASE_SCOPE);
		const element = elementWith(name, attrs, parent?.element ?? null, scope);
		parent?.element.childNodes.push(element);
		parent?.element.children.push(element);
		root ??= element;
		if (end[1] === "") open.push({ element, scope });
	}
	return open.length === 0 ? root : null;
}

function plainDocument(source: string): XmlReadDocument | null {
	try {
		const root = readPlainRoot(source);
		return root && new XmlReadDocument(root);
	} catch (error) {
		if (error instanceof NotWellFormed) return null;
		throw error;
	}
}

// -- Exports ------------------------------------------------------------------

export { plainDocument };
