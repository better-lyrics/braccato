import { XMLParser } from "fast-xml-parser";
import { describe, expect, it } from "vitest";
import { PARSER_OPTIONS } from "../ttml.js";
import { scanXml } from "../xml.js";

// The scanner may answer undefined, but whatever it does answer has to be what fast-xml-parser says.
const same = [
	`<?xml version="1.0" encoding='utf-8'?>\r\n<tt xmlns="n" xml:lang="en"><body><p a="1" x:b='"2"' >a\r\nb</p></body></tt>`,
	`<tt><p\tbegin = "1s"\nend="2s"b="3">x<br/><br /><y:br z="1"/> </p></tt>`,
	`<tt><p id="1" xml:id="2" a:b:c="3" xmlns:q="4" d:="5">x</p><a:b:c/></tt>`,
	"<tt>one<!-- <p> & -->two<![CDATA[<b> &amp;]]><![CDATA[]]>&#65;&#x1F600;&amp;lt;</tt>",
	"<tt><p>closed by any name</span><p>left open</tt><!-- & --> & ",
	"<tt></tt></tt></tt>",
];
const leftToFullParser = [
	"<!DOCTYPE tt><tt></tt>",
	"<tt/>",
	'<tt a="b>c"></tt>',
	"<tt><p begin>x</p></tt>",
	"<tt><p a=1>x</p></tt>",
	"<tt>R&B</tt>",
	"<tt>&hellip;</tt>",
	"<tt>&#7;</tt>",
	"<tt><constructor/></tt>",
	"<tt></tt></tt><p>",
	"<tt>< p></p></tt>",
	"<tt><p",
	"<tt><!-- never closed </tt>",
	`<tt>${"<p>".repeat(101)}</tt>`,
];

describe("scanXml", () => {
	it.each([true, false])("reads a document as fast-xml-parser does (prefixes stripped: %s)", (stripPrefixes) => {
		const parser = new XMLParser({ ...PARSER_OPTIONS, removeNSPrefix: stripPrefixes });
		for (const xml of same) {
			const expected = parser.parse(xml).filter((node: object) => "tt" in node);
			expect(scanXml(xml, stripPrefixes), xml).toEqual(expected);
		}
	});

	it("leaves anything out of the ordinary to it", () => {
		for (const xml of leftToFullParser) expect(scanXml(xml, true), xml).toBeUndefined();
	});
});
