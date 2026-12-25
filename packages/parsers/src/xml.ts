export type XmlAttributes = Record<string, string>;
export type XmlNode = Record<string, unknown>;

// Everything up to the root tag. A root tag that holds `$` or closes itself is left to the full parser:
// the namespace patch in ttml.ts rewrites the text of those in ways that change what they mean.
const PROLOG = /^\uFEFF?[ \t\n]*(?:<\?xml(?: [a-z]+=(?:"[\w.-]*"|'[\w.-]*'))* ?\?>[ \t\n]*)?(?=<tt\b[^>$]*(?<!\/)>)/;

// fast-xml-parser throws on or renames these.
const RESERVED_NAMES = new Set([
	"__proto__",
	"constructor",
	"prototype",
	"hasOwnProperty",
	"toString",
	"valueOf",
	"__defineGetter__",
	"__defineSetter__",
	"__lookupGetter__",
	"__lookupSetter__",
]);
const MAX_DEPTH = 100;

const ENTITY = /&(?:(amp|lt|gt|quot|apos)|#(\d{2,7})|#x([\da-fA-F]{2,6}));/g;
const OTHER_AMPERSAND = /&(?!(?:amp|lt|gt|quot|apos|#\d{2,7}|#x[\da-fA-F]{2,6});)/;
const NAMED: Record<string, string> = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'" };

const COLON = 58;
const SLASH = 47;
const EQUALS = 61;
const GREATER = 62;
const BANG = 33;

const NAME_CODES = new Uint8Array(128);
for (const char of "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_-.:") {
	NAME_CODES[char.charCodeAt(0)] = 1;
}

const isSpace = (code: number) => code === 32 || code === 10 || code === 9;

/** The text with its entities replaced, or undefined when it holds one this does not know. */
function decode(text: string): string | undefined {
	if (!text.includes("&")) return text;
	if (OTHER_AMPERSAND.test(text)) return undefined;
	let known = true;
	const decoded = text.replace(ENTITY, (_, name?: string, decimal?: string, hex?: string) => {
		if (name) return NAMED[name];
		const code = decimal ? Number.parseInt(decimal, 10) : Number.parseInt(hex as string, 16);
		if (code < 32 || code > 0x10ffff || (code >= 0xd800 && code <= 0xdfff)) {
			known = false;
			return "";
		}
		return String.fromCodePoint(code);
	});
	return known ? decoded : undefined;
}

/**
 * Reads a plainly written document into the nodes fast-xml-parser's `preserveOrder` mode gives, in a
 * fraction of the time. Answers undefined for anything out of the ordinary (a doctype, a boolean
 * attribute, a stray `&`, malformed markup), which the caller hands to fast-xml-parser, so how lenient
 * that is stays decided in one place.
 */
export function scanXml(source: string, stripPrefixes: boolean): XmlNode[] | undefined {
	const xml = source.includes("\r") ? source.replace(/\r\n?/g, "\n") : source;
	const prolog = PROLOG.exec(xml);
	if (!prolog) return undefined;

	const rootStart = prolog[0].length;
	const root: XmlNode[] = [];
	const parents: (XmlNode[] | undefined)[] = [];
	let siblings: XmlNode[] | undefined = root;
	let text = "";
	let at = rootStart;

	while (at < xml.length) {
		const open = xml.indexOf("<", at);
		if (open === -1) break;
		if (open > at) text += xml.slice(at, open);
		at = open + 1;
		let code = xml.charCodeAt(at);

		// Text runs on through a comment, so this comes before the text is stored.
		if (code === BANG && xml.startsWith("--", at + 1)) {
			const end = xml.indexOf("-->", at + 3);
			if (end === -1) return undefined;
			at = end + 3;
			continue;
		}

		if (text && siblings && siblings !== root) {
			const decoded = decode(text);
			if (decoded === undefined) return undefined;
			siblings.push({ "#text": decoded });
		}
		text = "";

		if (code === SLASH) {
			const end = xml.indexOf(">", at);
			if (end === -1) return undefined;
			const name = xml.slice(at + 1, end).trim();
			if (RESERVED_NAMES.has(stripPrefixes ? name.slice(name.indexOf(":") + 1) : name)) return undefined;
			// Like fast-xml-parser, any closing tag closes the open element, whatever its name.
			siblings = parents.pop();
			at = end + 1;
			continue;
		}

		if (!siblings) return undefined;

		if (code === BANG) {
			if (!xml.startsWith("[CDATA[", at + 1)) return undefined;
			const end = xml.indexOf("]]>", at + 8);
			if (end === -1) return undefined;
			siblings.push({ "#text": xml.slice(at + 8, end) });
			at = end + 3;
			continue;
		}

		const nameStart = at;
		let colon = -1;
		while (NAME_CODES[code] === 1) {
			if (code === COLON && colon === -1) colon = at;
			code = xml.charCodeAt(++at);
		}
		const name = xml.slice(stripPrefixes && colon !== -1 ? colon + 1 : nameStart, at);
		if (!/^[A-Za-z_]/.test(name) || RESERVED_NAMES.has(name)) return undefined;

		let attributes: XmlAttributes | undefined;
		let closed = false;
		while (code !== GREATER) {
			if (code === SLASH) {
				if (xml.charCodeAt(++at) !== GREATER) return undefined;
				closed = true;
				break;
			}
			if (isSpace(code)) {
				code = xml.charCodeAt(++at);
				continue;
			}

			let start = at;
			let colons = 0;
			let afterColon = at;
			while (NAME_CODES[code] === 1) {
				if (code === COLON) {
					colons++;
					afterColon = at + 1;
				}
				code = xml.charCodeAt(++at);
			}
			const end = at;
			while (isSpace(code)) code = xml.charCodeAt(++at);
			if (start === end || code !== EQUALS) return undefined;
			do code = xml.charCodeAt(++at);
			while (isSpace(code));
			if (code !== 34 && code !== 39) return undefined;
			const valueStart = at + 1;
			at = xml.indexOf(code === 34 ? '"' : "'", valueStart);
			if (at === -1) return undefined;
			code = xml.charCodeAt(++at);

			if (stripPrefixes) {
				if (xml.startsWith("xmlns", start) && (end === start + 5 || xml.charCodeAt(start + 5) === COLON)) continue;
				if (colons === 1) start = afterColon;
				if (start === end) continue;
			}
			const value = decode(xml.slice(valueStart, at - 1));
			if (value === undefined) return undefined;
			attributes ??= {};
			attributes[`@_${xml.slice(start, end)}`] = value;
		}
		// The namespace patch finds the end of the root tag at its first `>`, even one inside a value.
		if (nameStart === rootStart + 1 && xml.indexOf(">", nameStart) !== at) return undefined;
		at++;

		const children: XmlNode[] = [];
		siblings.push(attributes ? { [name]: children, ":@": attributes } : { [name]: children });
		if (closed) continue;
		if (parents.length > MAX_DEPTH) return undefined;
		parents.push(siblings);
		siblings = children;
	}
	return root;
}
