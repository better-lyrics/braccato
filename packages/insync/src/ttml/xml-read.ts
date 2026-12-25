import { XMLParser } from "fast-xml-parser";
import { withUnixLineBreaks } from "../line-breaks";
import {
	BASE_SCOPE,
	Entities,
	NotWellFormed,
	type Scope,
	decodeReferences,
	decodedAttr,
	elementWith,
	fail,
	scopeOf,
} from "./xml-read-parts";
import { plainDocument } from "./xml-read-plain";
import { type XmlReadCharacters, XmlReadDocument, type XmlReadElement } from "./xml-read-tree";
import { xmlWellFormednessError } from "./xml-validate";

// -- Types --------------------------------------------------------------------

type XmlReadResult = { ok: true; doc: XmlReadDocument } | { ok: false; message: string };

// -- Constants ----------------------------------------------------------------

const DECLARED_ENTITY = /<!ENTITY\s+([A-Za-z_][\w.-]*)\s+(["'])([\s\S]*?)\2\s*>/g;
const PARSER = new XMLParser({
	preserveOrder: true,
	ignoreAttributes: false,
	attributeNamePrefix: "",
	trimValues: false,
	parseTagValue: false,
	parseAttributeValue: false,
	processEntities: false,
	ignoreDeclaration: true,
	ignorePiTags: true,
	cdataPropName: "#cdata",
	commentPropName: "#comment",
});

// -- Entities -----------------------------------------------------------------

// Expanding each value as it is declared means it can refer only to earlier entities, so no cycle can form.
function declaredEntities(source: string): Entities {
	const entities = new Entities();
	for (const [, name, , value] of source.matchAll(DECLARED_ENTITY)) {
		entities.declare(name, decodeReferences(value, entities));
	}
	return entities;
}

// -- Building -----------------------------------------------------------------

type ParsedNode = Record<string, unknown>;

const isParsedNode = (value: unknown): value is ParsedNode => typeof value === "object" && value !== null;

function parsedNodes(value: unknown): ParsedNode[] {
	return Array.isArray(value) ? value.filter(isParsedNode) : [];
}

const parsedTagName = (node: ParsedNode) => Object.keys(node).find((key) => key !== ":@") ?? "";

function innerText(node: ParsedNode, key: string): string {
	return parsedNodes(node[key])
		.map((inner) => String(inner["#text"] ?? ""))
		.join("");
}

function rawAttrs(node: ParsedNode): [string, string][] {
	const attrs = node[":@"];
	return isParsedNode(attrs) ? Object.entries(attrs).map(([name, value]) => [name, String(value)]) : [];
}

function readCharacters(node: ParsedNode, entities: Entities): XmlReadCharacters | null {
	if ("#text" in node) {
		const raw = String(node["#text"]);
		if (raw.includes("]]>")) fail("text holds ']]>'");
		return { kind: "text", text: decodeReferences(raw, entities) };
	}
	if ("#cdata" in node) return { kind: "cdata", text: innerText(node, "#cdata") };
	if (!("#comment" in node)) return null;
	const text = innerText(node, "#comment");
	if (text.includes("--") || text.endsWith("-")) fail("a comment holds '--'");
	return { kind: "comment", text };
}

function readElement(
	node: ParsedNode,
	parent: XmlReadElement | null,
	parentScope: Scope,
	entities: Entities,
): XmlReadElement {
	const tagName = parsedTagName(node);
	const attrs = rawAttrs(node).map((attr) => decodedAttr(attr, entities));
	const scope = scopeOf(attrs, parentScope);
	const element = elementWith(tagName, attrs, parent, scope);
	for (const child of parsedNodes(node[tagName])) {
		const characters = readCharacters(child, entities);
		const read = characters ?? readElement(child, element, scope, entities);
		element.childNodes.push(read);
		if (read.kind === "element") element.children.push(read);
	}
	return element;
}

// The parser drops text after the last markup, which well-formed XML forbids.
function readRoot(source: string, nodes: readonly ParsedNode[], entities: Entities): XmlReadElement {
	if (source.slice(source.lastIndexOf(">") + 1).trim() !== "") fail("text after the root");
	const elements = nodes.filter((node) => !("#text" in node || "#comment" in node || "#cdata" in node));
	if (elements.length !== 1) fail("the document holds more or less than one root element");
	for (const node of nodes) {
		if ("#cdata" in node || ("#text" in node && String(node["#text"]).trim() !== "")) fail("text outside the root");
	}
	return readElement(elements[0], null, BASE_SCOPE, entities);
}

// -- Functions ----------------------------------------------------------------

function readXmlDocument(source: string): XmlReadResult {
	const normalized = withUnixLineBreaks(source);
	const plain = plainDocument(normalized);
	if (plain) return { ok: true, doc: plain };
	const message = xmlWellFormednessError(normalized);
	if (message !== null) return { ok: false, message };
	try {
		const parsed: unknown = PARSER.parse(normalized);
		const root = readRoot(normalized, parsedNodes(parsed), declaredEntities(normalized));
		return { ok: true, doc: new XmlReadDocument(root) };
	} catch (error) {
		if (error instanceof NotWellFormed) return { ok: false, message: error.message };
		throw error;
	}
}

// -- Exports ------------------------------------------------------------------

export type { XmlReadResult };
export { readXmlDocument };
