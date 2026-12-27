import { detectFormat } from "@braccato/parsers/format";
import type { StyleWindow } from "./styleWindow.js";
import type { LyricFormat, Token, TokenType } from "./types.js";

/** Appends text to `out`, extending the last token when it has the same type, so no two neighbours share a type. */
export function pushToken(out: Token[], type: TokenType, text: string): void {
	if (!text) return;
	const last = out[out.length - 1];
	if (last && last.type === type) last.text += text;
	else out.push({ type, text });
}

// -- Line formats --------------------------

const LINE_BREAK = /(\r\n|\n|\r)/;

const META_LINE = /^(\s*)\[([a-zA-Z#]+):(.*)\](\s*)$/;

function metaLine(line: string, out: Token[]): boolean {
	const m = META_LINE.exec(line);
	if (!m) return false;
	pushToken(out, "text", m[1]);
	pushToken(out, "punct", "[");
	pushToken(out, "meta", m[2]);
	pushToken(out, "punct", ":");
	pushToken(out, "value", m[3]);
	pushToken(out, "punct", "]");
	pushToken(out, "text", m[4]);
	return true;
}

const LRC_LINE_STAMP = /^\[(\d+:\d+(?:[.:]\d+)?)\]/;
const QRC_LINE_STAMP = /^\[(\d+,\d+)\]/;
const LRC_WORD_STAMP = /<(\d+:\d+(?:[.:]\d+)?)>/g;
const QRC_WORD_STAMP = /\((\d+,\d+)\)/g;
const VOICE = /^(\s*)(v\d+|bg):/;

function timedLine(line: string, out: Token[], lrc: boolean, end: number, window?: StyleWindow): void {
	if (metaLine(line, out)) return;
	const lead = lrc ? LRC_LINE_STAMP : QRC_LINE_STAMP;
	let rest = line;
	for (let m = lead.exec(rest); m; m = lead.exec(rest)) {
		pushToken(out, "punct", "[");
		pushToken(out, "timestamp", m[1]);
		pushToken(out, "punct", "]");
		rest = rest.slice(m[0].length);
		if (!lrc) break;
	}
	const voice = lrc && VOICE.exec(rest);
	if (voice) {
		pushToken(out, "text", voice[1]);
		pushToken(out, "agent", voice[2]);
		pushToken(out, "punct", ":");
		rest = rest.slice(voice[0].length);
	}
	const stamp = lrc ? LRC_WORD_STAMP : QRC_WORD_STAMP;
	const start = end - rest.length;
	// A stamp touching the window can begin before it. Include a stamp at the
	// right edge too, since two adjacent stamps share their punctuation token.
	stamp.lastIndex =
		window && window.from > start ? Math.max(0, rest.lastIndexOf(lrc ? "<" : "(", window.from - start - 1)) : 0;
	let at = 0;
	for (let m = stamp.exec(rest); m && (!window || m.index + start <= window.to); m = stamp.exec(rest)) {
		pushToken(out, "text", rest.slice(at, m.index));
		pushToken(out, "punct", lrc ? "<" : "(");
		pushToken(out, "wordTime", m[1]);
		pushToken(out, "punct", lrc ? ">" : ")");
		at = stamp.lastIndex;
	}
	pushToken(out, "text", rest.slice(at));
}

const SRT_CUE = /^(\s*)(\d{2}:\d{2}:\d{2}[,.]\d{3})(\s*-->\s*)(\d{2}:\d{2}:\d{2}[,.]\d{3})(.*)$/;

function srtLine(line: string, out: Token[]): void {
	const cue = SRT_CUE.exec(line);
	if (cue) {
		pushToken(out, "text", cue[1]);
		pushToken(out, "timestamp", cue[2]);
		pushToken(out, "punct", cue[3]);
		pushToken(out, "timestamp", cue[4]);
		pushToken(out, "text", cue[5]);
	} else if (/^\s*\d+\s*$/.test(line)) pushToken(out, "meta", line);
	else pushToken(out, "text", line);
}

// -- TTML --------------------------

const TIME_ATTRS = new Set(["begin", "end", "dur"]);
const AGENT_ATTRS = new Set(["ttm:agent", "ttm:role", "xml:id"]);
const HEAD_TAGS = new Set(["head", "tt:head"]);

// Keep source offsets in checkpoints. Sliced names can retain one whole old
// textarea value per edit, especially in documents with long namespace prefixes.
interface OpenElement {
	from: number;
	to: number;
	isBg: boolean;
}

/** Open TTML elements at the start of a text run or a named tag. */
export interface XmlCheckpoint {
	at: number;
	open: OpenElement[];
}

export function tokenizeXml(
	src: string,
	start?: XmlCheckpoint,
	to = src.length,
	checkpoints?: XmlCheckpoint[],
): Token[] {
	const out: Token[] = [];
	const open: OpenElement[] = [];
	const openCount = new Map<string, number>();
	// Match directly in the document. Quotes never consume the next tag's delimiter,
	// even while a user is editing an incomplete value.
	const tagHead = /<(\/?)([\w:.-]*)/y;
	const attr = /(\s+)([\w:.-]+)(?:\s*=\s*)?("[^">]*"|'[^'>]*')?/y;
	let bgDepth = 0;
	let headDepth = 0;
	const elementName = ({ from, to }: OpenElement) => src.slice(from, to);
	const enter = (element: OpenElement, name = elementName(element)) => {
		open.push(element);
		openCount.set(name, (openCount.get(name) ?? 0) + 1);
		if (element.isBg) bgDepth++;
		if (HEAD_TAGS.has(name)) headDepth++;
	};
	if (start) for (const element of start.open) enter(element);
	let i = start?.at ?? 0;
	const last = checkpoints?.at(-1);
	let resume = (last ? last.at + last.open.length : 0) + 1024;
	while (i < src.length) {
		// Finish a token that crosses the right edge, including delimiters shared by neighbouring tags.
		if (i >= to && (src[i] !== "<" || i - (out.at(-1)?.text.length ?? 0) >= to)) break;
		if (checkpoints && i >= resume && (src[i] !== "<" || /^<\/?[\w:.-]/.test(src.slice(i, i + 3)))) {
			checkpoints.push({ at: i, open: open.slice() });
			// Space snapshots in proportion to their size for deeply nested input.
			resume = i + 1024 + open.length;
		}
		if (src.startsWith("<!--", i) || src.startsWith("<?", i)) {
			const close = src.startsWith("<!--", i) ? "-->" : "?>";
			const end = src.indexOf(close, i);
			const j = end < 0 ? src.length : end + close.length;
			pushToken(out, "comment", src.slice(i, j));
			i = j;
			continue;
		}
		if (src[i] === "<") {
			const end = src.indexOf(">", i);
			const j = end < 0 ? src.length : end + 1;
			tagHead.lastIndex = i;
			const head = tagHead.exec(src) as RegExpExecArray;
			const closing = head[1] === "/";
			const name = head[2];
			pushToken(out, "punct", closing ? "</" : "<");
			pushToken(out, "tag", name);
			let pos = tagHead.lastIndex;
			// Include adjacent equals signs, quotes and tag delimiters in one slice.
			let punctuation = pos;
			let isBg = false;
			while (pos < j && src[pos] !== ">") {
				attr.lastIndex = pos;
				const m = attr.exec(src);
				if (!m) break;
				pushToken(out, "punct", src.slice(punctuation, pos));
				out.push({ type: "text", text: m[1] }, { type: "attr", text: m[2] });
				punctuation = pos + m[1].length + m[2].length;
				pos = attr.lastIndex;
				const value = m[3];
				if (value && value.length > 2) {
					const inner = value.slice(1, -1);
					const type: TokenType = TIME_ATTRS.has(m[2]) ? "timestamp" : AGENT_ATTRS.has(m[2]) ? "agent" : "value";
					out.push({ type: "punct", text: src.slice(punctuation, pos - value.length + 1) }, { type, text: inner });
					punctuation = pos - 1;
					if (m[2] === "ttm:role" && inner === "x-bg") isBg = true;
				}
			}
			pushToken(out, "punct", src.slice(punctuation, j));
			if (!closing && (end < 0 || src[end - 1] !== "/")) {
				enter({ from: i + 1, to: tagHead.lastIndex, isBg }, name);
			} else if (closing && openCount.get(name)) {
				// Unmatched close tags are ignored; a matching one also closes anything still open inside it.
				while (open.length) {
					const closed = open.pop()!;
					const closedName = elementName(closed);
					openCount.set(closedName, (openCount.get(closedName) ?? 1) - 1);
					if (closed.isBg) bgDepth--;
					if (HEAD_TAGS.has(closedName)) headDepth--;
					if (closedName === name) break;
				}
			}
			i = j;
			continue;
		}
		const next = src.indexOf("<", i);
		const j = next < 0 ? src.length : next;
		pushToken(out, headDepth > 0 ? "meta" : bgDepth > 0 ? "bgText" : "text", src.slice(i, j));
		i = j;
	}
	return out;
}

// -- Entry --------------------------

const BYTE_ORDER_MARK = "\uFEFF";

/**
 * Splits `src` into the tokens the built-in renderers draw: adjacent tokens never share a type, and their
 * concatenated text equals `src`. Render each token as `<span class="bh-<type>">` (or a plain text node for
 * `text`) to reproduce `highlightInto` exactly. Without `format`, it is detected with `detectFormat`.
 */
export function tokenize(src: string, format: LyricFormat = detectFormat(src)): Token[] {
	return format === "ttml" ? tokenizeXml(src) : tokenizeLines(src, format, 0);
}

export function tokenizeLines(src: string, format: LyricFormat, start: number, window?: StyleWindow): Token[] {
	if (format !== "srt" && format !== "lrc" && format !== "qrc") return src ? [{ type: "text", text: src }] : [];
	// Only a byte order mark at the very start of the document may precede a stamp.
	let marks = 0;
	if (!start) while (src.startsWith(BYTE_ORDER_MARK, marks)) marks++;
	const out: Token[] = [];
	pushToken(out, "text", src.slice(0, marks));
	let end = start + marks;
	src
		.slice(marks)
		.split(LINE_BREAK)
		.forEach((part, index) => {
			end += part.length;
			if (index % 2) pushToken(out, "text", part);
			else if (format === "srt") srtLine(part, out);
			else timedLine(part, out, format === "lrc", end, window);
		});
	return out;
}
