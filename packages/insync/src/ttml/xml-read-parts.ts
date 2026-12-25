import { type XmlReadAttr, XmlReadElement } from "./xml-read-tree";

// -- Types --------------------------------------------------------------------

type Scope = ReadonlyMap<string | null, string | null>;

// -- Constants ----------------------------------------------------------------

const XML_NS = "http://www.w3.org/XML/1998/namespace";
const XMLNS_NS = "http://www.w3.org/2000/xmlns/";

const MAX_ENTITY_EXPANSION = 1_000_000;
const PREDEFINED_ENTITIES: Readonly<Record<string, string>> = { lt: "<", gt: ">", amp: "&", quot: '"', apos: "'" };
const REFERENCE = /&(?:(#x[0-9A-Fa-f]+|#[0-9]+|[A-Za-z_][\w.-]*);)?/g;
const ATTRIBUTE_WHITESPACE = /[\t\n\r]/g;

const BASE_SCOPE: Scope = new Map([
	["xml", XML_NS],
	["xmlns", XMLNS_NS],
]);

// -- Errors -------------------------------------------------------------------

class NotWellFormed extends Error {}

function fail(message: string): never {
	throw new NotWellFormed(message);
}

// -- Entities -----------------------------------------------------------------

class Entities {
	private readonly values: Record<string, string> = { ...PREDEFINED_ENTITIES };
	private remaining = MAX_ENTITY_EXPANSION;

	declare(name: string, value: string): void {
		if (!Object.hasOwn(this.values, name)) this.values[name] = value;
	}

	expand(name: string): string {
		const value = Object.hasOwn(this.values, name) ? this.values[name] : fail(`entity '${name}' is not defined`);
		this.remaining -= value.length;
		return this.remaining >= 0 ? value : fail("entities expand past the size limit");
	}
}

// -- Characters ---------------------------------------------------------------

function isXmlCharacter(code: number): boolean {
	return (
		code === 0x9 ||
		code === 0xa ||
		code === 0xd ||
		(code >= 0x20 && code <= 0xd7ff) ||
		(code >= 0xe000 && code <= 0xfffd) ||
		(code >= 0x10000 && code <= 0x10ffff)
	);
}

function decodeReferences(raw: string, entities: Entities): string {
	if (!raw.includes("&")) return raw;
	return raw.replace(REFERENCE, (_whole, reference: string | undefined) => {
		if (reference === undefined) fail("an ampersand starts no reference");
		if (!reference.startsWith("#")) return entities.expand(reference);
		const code =
			reference[1] === "x" ? Number.parseInt(reference.slice(2), 16) : Number.parseInt(reference.slice(1), 10);
		return isXmlCharacter(code)
			? String.fromCodePoint(code)
			: fail(`character reference '${reference}' is not allowed`);
	});
}

// -- Names --------------------------------------------------------------------

function splitName(name: string): [prefix: string | null, localName: string] {
	if (!name.includes(":")) return [null, name];
	const parts = name.split(":");
	if (parts.length > 2 || parts.some((part) => part === "")) fail(`'${name}' is not a qualified name`);
	return [parts[0], parts[1]];
}

function scopeOf(attrs: readonly (readonly [string, string])[], parent: Scope): Scope {
	if (!attrs.some(([name]) => name.startsWith("xmlns"))) return parent;
	const declarations = attrs.filter(([name]) => name === "xmlns" || name.startsWith("xmlns:"));
	if (declarations.length === 0) return parent;
	const scope = new Map(parent);
	for (const [name, value] of declarations) {
		if (name === "xmlns") scope.set(null, value === "" ? null : value);
		else if (value === "") fail(`prefix '${name.slice(6)}' is bound to no namespace`);
		else scope.set(name.slice(6), value);
	}
	return scope;
}

function resolve(scope: Scope, prefix: string): string {
	const uri = scope.get(prefix);
	return uri ?? fail(`namespace prefix '${prefix}' is not defined`);
}

// -- Building -----------------------------------------------------------------

function decodedAttr([name, raw]: readonly [string, string], entities: Entities): [string, string] {
	if (raw.includes("<")) fail(`attribute '${name}' holds '<'`);
	return [name, decodeReferences(raw.replace(ATTRIBUTE_WHITESPACE, " "), entities)];
}

function readAttr([name, value]: readonly [string, string], scope: Scope): XmlReadAttr {
	if (name === "xmlns") return { name, value, prefix: null, localName: name, namespaceURI: XMLNS_NS };
	const [prefix, localName] = splitName(name);
	return { name, value, prefix, localName, namespaceURI: prefix === null ? null : resolve(scope, prefix) };
}

function elementWith(
	tagName: string,
	attrs: readonly (readonly [string, string])[],
	parent: XmlReadElement | null,
	scope: Scope,
): XmlReadElement {
	const [prefix, localName] = splitName(tagName);
	if (prefix === "xmlns") fail(`element '${tagName}' uses the xmlns prefix`);
	const namespaceURI = prefix === null ? (scope.get(null) ?? null) : resolve(scope, prefix);
	const attributes = attrs.map((attr) => readAttr(attr, scope));
	return new XmlReadElement(tagName, prefix, localName, namespaceURI, attributes, parent);
}

// -- Exports ------------------------------------------------------------------

export type { Scope };
export { BASE_SCOPE, decodedAttr, decodeReferences, elementWith, Entities, fail, NotWellFormed, scopeOf };
