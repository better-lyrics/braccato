import { describe, expect, it } from "vitest";
import { readXmlDocument } from "./xml-read";
import type { XmlReadNode } from "./xml-read-tree";

// A comment makes a document one the parser reads instead of the one-pass reader.
const throughTheParser = (source: string) => readXmlDocument(`${source}<!-- -->`);

function outline(node: XmlReadNode): unknown {
	if (node.kind !== "element") return node;
	const { tagName, prefix, localName, namespaceURI, attributes, childNodes } = node;
	return { tagName, prefix, localName, namespaceURI, attributes, childNodes: childNodes.map(outline) };
}

const read = (result: ReturnType<typeof readXmlDocument>) => result.ok && outline(result.doc.documentElement);

const READ = [
	'<?xml version="1.0" encoding="UTF-8"?>\n<tt xmlns="urn:a" xmlns:b="urn:b"><b:p b:k="1" k=\'"\' >a <i/> b</b:p>\n</tt>\n',
	'<a x="&lt;&#38;&#x41;\t\n&#10;">&amp;lt; &quot;愛&apos; > \r\n</a>',
	'<a xmlns:p="urn:1"><b xmlns:p="urn:2" xmlns=""><p:c/></b><p:c/></a>',
	`${"<a>".repeat(95)}deep${"</a>".repeat(95)}`,
];

const REFUSED = [
	"<a><b></a></b>",
	"<a/><b/>",
	"<a/>text",
	'<a x="1" x="2"/>',
	'<a x="1"y="2"/>',
	'<a x="<"/>',
	"<a>]]></a>",
	"<a>&nope;</a>",
	"<a>& b</a>",
	"<a>&#0;</a>",
	"<p:a/>",
	'<a xmlns:p=""/>',
	"<xmlns:a/>",
	"<a:b:c/>",
	"<a",
	"",
];

describe("readXmlDocument", () => {
	it.each(READ)("reads %j in one pass as the parser does", (source) => {
		expect(readXmlDocument(source).ok).toBe(true);
		expect(read(readXmlDocument(source))).toEqual(read(throughTheParser(source)));
	});

	it.each(REFUSED)("refuses %j", (source) => {
		expect(readXmlDocument(source).ok).toBe(false);
	});
});
