import { type X2jOptions, XMLParser } from "fast-xml-parser";
import { uniqueNames } from "./credits.js";
import { EXPRESSION_NS, normalizeExpressions } from "./expression.js";
import { isTtml } from "./formatPredicates.js";
import { type InstrumentalBreakOptions, insertInstrumentalBreaks } from "./instrumentalBreaks.js";
import type { MetadataElement, SpanElement, TtmlRoot, TtmlRootObject } from "./ttmlTypes.js";
import type { Lyric, LyricMetadata, LyricParser, LyricPart } from "./types.js";

/**
 * Parse time in hh:mm:ss.xx or offset-time with unit indicators "h", "m", "s", "ms" (e.g 432.25s)
 */
function parseTime(timeStr: string | number | undefined): number {
	if (!timeStr) return 0;
	if (typeof timeStr === "number") return timeStr;

	if (/^[\d.]+(?:ms|[hms])$/.test(timeStr)) {
		const value = Number.parseFloat(timeStr);
		if (timeStr.endsWith("h")) return Math.round(value * 60 * 60 * 1000);
		if (timeStr.endsWith("m")) return Math.round(value * 60 * 1000);
		return Math.round(timeStr.endsWith("ms") ? value : value * 1000);
	}

	// parseInt stops at the next colon. Only slice the fields that start later in the clock.
	const clock = timeStr.replace(/[^0-9.:]/g, "");
	const first = clock.indexOf(":");
	if (first < 0) return Math.round(Number.parseFloat(clock) * 1000);
	const second = clock.indexOf(":", first + 1);
	if (second >= 0 && clock.includes(":", second + 1)) return 0;
	const seconds = Number.parseFloat(clock.slice((second < 0 ? first : second) + 1));
	const minutes = Number.parseInt(second < 0 ? clock : clock.slice(first + 1), 10);
	const hours = second < 0 ? 0 : Number.parseInt(clock, 10);
	return Math.round(hours * 3600 * 1000 + minutes * 60 * 1000 + seconds * 1000);
}

export { parseTime as parseTTMLTime };

// -- Agents --------------------------------------------

function extractAgentMapping(metadataElements: MetadataElement[]): Map<string, string> {
	const mapping = new Map<string, string>();
	let voiceIndex = 0;
	for (const agent of metadataElements) {
		if (!("agent" in agent)) continue;
		const originalId = agent[":@"]?.id;
		const agentType = agent[":@"]?.type;
		if (!originalId) continue;

		if (agentType === "person" || agentType === "character") {
			voiceIndex++;
			mapping.set(originalId, `v${voiceIndex}`);
		} else {
			mapping.set(originalId, "v1000");
		}
	}
	return mapping;
}

// -- Spans --------------------------------------------

/**
 * The text of a timed span. Apple and AMLL both put the word straight inside the timed span, but a
 * document that wraps it in a further untimed span is still readable, so the whole subtree counts.
 */
function collectSpanText(children: SpanElement[] | undefined): string {
	if (!children) return "";
	let text = "";
	for (const child of children) {
		if (typeof child["#text"] === "string") text += child["#text"];
		else if (child.span) text += collectSpanText(child.span);
	}
	return text;
}

function parseLyricPart(
	paragraph: SpanElement[],
	beginTime: number,
): { parts: LyricPart[]; text: string; isWordSynced: boolean } {
	if (paragraph.length === 1 && paragraph[0]["#text"]) {
		return { parts: [], text: paragraph[0]["#text"], isWordSynced: false };
	}

	let text = "";
	const parts: LyricPart[] = [];
	let isWordSynced = false;
	let backgroundGroup = 0;
	// Adjacent syllables often share a boundary, including across a plain space.
	let lastEnd: string | undefined;
	let lastEndMs = 0;
	const append = (span: SpanElement, isBackground: boolean) => {
		const words = span["#text"] || collectSpanText(span.span);
		if (!words) return;
		let part: LyricPart;
		if (span["#text"]) {
			const last = parts[parts.length - 1];
			part = {
				startTimeMs: last ? last.startTimeMs + last.durationMs : beginTime,
				durationMs: 0,
				words,
				isBackground,
			};
		} else {
			const meta = span[":@"];
			const begin = meta?.begin;
			const startTimeMs = begin === lastEnd ? lastEndMs : parseTime(begin);
			lastEnd = meta?.end;
			lastEndMs = parseTime(lastEnd);
			part = {
				startTimeMs,
				durationMs: lastEndMs - startTimeMs,
				isBackground,
				words,
				explicit: meta?.explicit === "true" || meta?.obscene === "true",
			};
			if (typeof meta?.expression === "object") part.expression = meta.expression;
			isWordSynced = true;
		}
		if (isBackground) part.backgroundGroup = backgroundGroup;
		parts.push(part);
		text += words;
	};

	const isTimedText = (span: SpanElement) => Boolean(span[":@"]?.begin) && collectSpanText(span.span) !== "";
	let lineHasTimedSpans: boolean | undefined;
	for (const element of paragraph) {
		const meta = element[":@"];
		if (meta?.role !== "x-bg") {
			append(element, false);
			continue;
		}

		const children = element.span ?? [];
		const partsBefore = parts.length;
		// The outer x-bg timing counts as a word only on a word-timed line, and only
		// when there are no nested timings. The timed words may follow this group.
		const timedGroup = meta.begin && meta.end && !children.some((child) => child[":@"]?.begin);
		if (timedGroup) {
			lineHasTimedSpans ??= paragraph.some((span) =>
				span[":@"]?.role === "x-bg" ? span.span?.some(isTimedText) : isTimedText(span),
			);
		}
		if (timedGroup && lineHasTimedSpans) append(element, true);
		else for (const child of children) append(child, true);
		if (parts.length > partsBefore) backgroundGroup++;
	}

	return { parts: isWordSynced ? parts : [], text, isWordSynced };
}

// -- Parser --------------------------------------------

// Strip even undeclared prefixes. Keep malformed names distinct from the bare TTML names.
function localName(name: string): string {
	const colon = name.indexOf(":");
	return colon < 0 || name.startsWith("/") || name.includes(":", colon + 1) ? name : name.slice(colon + 1);
}

const SHARED_OPTIONS: X2jOptions = {
	trimValues: false,
	jPath: false,
	preserveOrder: true,
	allowBooleanAttributes: true,
	parseAttributeValue: false,
	parseTagValue: false,
	htmlEntities: true,
};

const PARSER_OPTIONS: X2jOptions = {
	...SHARED_OPTIONS,
	// In preserveOrder mode attributes already have a separate object.
	attributeNamePrefix: "",
	ignoreAttributes: (name) => name === "xmlns" || name.startsWith("xmlns:") || !localName(name),
	transformTagName: localName,
	transformAttributeName: (name) => {
		const attr = localName(name);
		// Preserve unrelated attributes even if the XML reader reserves their bare names.
		return attr === "constructor" || attr === "__proto__" || attr === "prototype" ? `@_${attr}` : attr;
	},
};

let xmlParser: XMLParser | undefined;
let expressionParser: XMLParser | undefined;

export interface ParseTTMLOptions extends InstrumentalBreakOptions {
	/** Used for the outro instrumental when the document's `<body>` carries no `dur`. */
	songDurationMs?: number;
}

export interface ParsedTTML {
	lyrics: Lyric[];
	isWordSynced: boolean;
	language?: string;
}

/**
 * Find the `<metadata>` child that holds `key`, either directly or nested one container deep, and
 * return the whole element so both its own attributes and its children are reachable.
 */
function findInMetadata(
	metadataArray: MetadataElement[],
	key: "translations" | "transliterations" | "songwriters",
): MetadataElement | null {
	const direct = metadataArray.find((e) => key in e);
	if (direct?.[key]) return direct;

	for (const element of metadataArray) {
		for (const value of Object.values(element)) {
			if (Array.isArray(value)) {
				const nested = value.find((e): e is MetadataElement => typeof e === "object" && e !== null && key in e);
				if (nested?.[key]) return nested;
			}
		}
	}
	return null;
}

/**
 * Reads the document into its `<tt>` element, or null for anything that is not one.
 *
 * `parse` throws on a document it will not read at all, nesting past its own depth cap among them.
 * Null is the only thing this says about input it cannot use, so a throw says it the same way rather
 * than reaching a caller that has no channel for it.
 */
function readTtmlRoot(xml: string): TtmlRootObject | null {
	// Expression channels are identified by namespace URI. Keep declarations
	// and prefixes until their scopes have been resolved.
	const expressive = xml.includes(EXPRESSION_NS);
	let parser: XMLParser;
	if (expressive) {
		expressionParser ??= new XMLParser({ ...SHARED_OPTIONS, ignoreAttributes: false });
		parser = expressionParser;
	} else {
		xmlParser ??= new XMLParser(PARSER_OPTIONS);
		parser = xmlParser;
	}

	// A TTML document that arrived inside a JSON string keeps its escaped quotes.
	const cleanedXml = xml.replace(/\\"/g, '"');

	let rawObj: TtmlRoot;
	try {
		rawObj = parser.parse(cleanedXml) as TtmlRoot;
		if (expressive) normalizeExpressions(rawObj as unknown as Record<string, unknown>[]);
	} catch {
		return null;
	}

	return (Array.isArray(rawObj) ? rawObj.find((e) => "tt" in e) : undefined) ?? null;
}

function readMetadataElements(ttContainer: TtmlRootObject | null): MetadataElement[] {
	return ttContainer?.tt?.find((e) => e.head)?.head?.find((e) => "metadata" in e)?.metadata ?? [];
}

// Apple and lrc.red keep a `<songwriters>` list inside their own metadata container; Composer writes
// one `<composer:meta key="songwriter">` pair per name, which the namespace strip leaves as `meta`.
function readSongwriters(metadataElements: MetadataElement[]): string[] {
	const names: string[] = [];

	const listElement = findInMetadata(metadataElements, "songwriters");
	for (const container of listElement?.songwriters ?? []) {
		names.push(collectSpanText(container.songwriter));
	}

	for (const element of metadataElements) {
		if (!("meta" in element)) continue;
		const attributes = element[":@"];
		const key = attributes?.key;
		if ((key === "songwriter" || key === "songwriters") && attributes?.value) names.push(attributes.value);
	}

	return uniqueNames(names);
}

// A caller reading lines and credits from one document parses its XML once: the credits of the last parse are kept.
let lastParsedCredits: { xml: string; songwriters: string[] } | null = null;

// Element names are literal. A Composer key may use entity references.
function mayCreditWriters(xml: string): boolean {
	return xml.includes("metadata") && (xml.includes("songwriter") || xml.includes("&"));
}

function songwritersOf(xml: string): string[] {
	if (lastParsedCredits?.xml === xml) return [...lastParsedCredits.songwriters];
	return mayCreditWriters(xml) ? readSongwriters(readMetadataElements(readTtmlRoot(xml))) : [];
}

export function parseTTMLContent(xml: string, options: ParseTTMLOptions = {}): ParsedTTML {
	const ttContainer = readTtmlRoot(xml);
	const metadataElements = readMetadataElements(ttContainer);
	lastParsedCredits = mayCreditWriters(xml) ? { xml, songwriters: readSongwriters(metadataElements) } : null;
	if (!ttContainer?.tt) return { lyrics: [], isWordSynced: false };

	const tt = ttContainer.tt;
	const ttBodyContainer = tt.find((e) => e.body);
	const ttBody = ttBodyContainer?.body;
	const ttMeta = ttBodyContainer?.[":@"];

	const language = ttContainer[":@"]?.lang || ttMeta?.lang;

	if (!ttBody) return { lyrics: [], isWordSynced: false, language };

	const lyrics: Lyric[] = [];
	const translationsElement = findInMetadata(metadataElements, "translations");
	const transliterationsElement = findInMetadata(metadataElements, "transliterations");
	const byKey = translationsElement || transliterationsElement ? new Map<string, Lyric[]>() : null;
	const agentMapping = extractAgentMapping(metadataElements);

	const lines = ttBody.flatMap((e) => e.div ?? []).filter((e) => e != null && "p" in e);
	if (!lines[0]?.[":@"]) return { lyrics: [], isWordSynced: false, language };

	let isWordSynced = false;

	for (const line of lines) {
		const meta = line[":@"];
		if (!meta?.begin) continue;

		const beginTimeMs = parseTime(meta.begin);
		const endTimeMs = parseTime(meta.end);

		const partParse = parseLyricPart(line.p, beginTimeMs);
		if (partParse.isWordSynced) isWordSynced = true;

		const rawAgent = meta.agent;
		const normalizedAgent = rawAgent ? (agentMapping.get(rawAgent) ?? rawAgent) : undefined;

		const rawKey = meta.key;
		const lyric: Lyric = {
			agent: normalizedAgent,
			durationMs: endTimeMs - beginTimeMs,
			parts: partParse.parts,
			startTimeMs: beginTimeMs,
			words: partParse.text,
			key: rawKey ?? String(lyrics.length),
		};
		lyrics.push(lyric);
		// A repeated chorus can share one key. Its translation belongs to every occurrence.
		if (rawKey && byKey) {
			const matches = byKey.get(rawKey);
			if (matches) matches.push(lyric);
			else byKey.set(rawKey, [lyric]);
		}
	}

	// -- Translations --------------------------------------------
	// Two dialects reach this parser. Apple hangs the language off each `<translation>` and the line
	// key off the `<text>` inside it; the dialect this package shipped first hangs the language off
	// `<translations>` and the line key off `<translation>`. Both are read.
	if (translationsElement) {
		const outerLang = translationsElement[":@"]?.lang;
		const containers = translationsElement.translations ?? [];

		for (const container of containers) {
			const lang = container[":@"]?.lang ?? outerLang;
			const containerFor = container[":@"]?.for;

			for (const item of container.translation ?? []) {
				const forKey = item[":@"]?.for ?? containerFor;
				// The whole subtree, so a `<text>` that wraps its translation in further elements reads
				// the same as a bare one. 0.1.x used textContent and gathered it the same way.
				const text = collectSpanText(item.text);
				if (!lang || !text || !forKey) continue;

				for (const line of byKey?.get(forKey) ?? []) {
					if (!line.translations) line.translations = {};
					line.translations[lang] = text;
					// `translation` predates `translations` in this package's published shape. The first
					// language wins so a consumer reading it keeps getting one stable answer.
					if (!line.translation) line.translation = { text, lang };
				}
			}
		}
	}

	// -- Transliterations --------------------------------------------
	if (transliterationsElement) {
		const containers = transliterationsElement.transliterations ?? [];

		for (const container of containers) {
			for (const item of container.transliteration ?? []) {
				const forKey = item[":@"]?.for;
				// A `for` also reaches this loop on a child that is not a `<text>`, and that child has no
				// paragraph to read, so the item is passed over rather than parsed.
				const paragraph = item.text;
				if (!forKey || !paragraph) continue;

				for (const line of byKey?.get(forKey) ?? []) {
					const parseResult = parseLyricPart(paragraph, line.startTimeMs);
					line.romanization = parseResult.text;
					if (parseResult.parts.length > 0) line.timedRomanization = parseResult.parts;
				}
			}
		}
	}

	const songDurationMs = ttMeta?.dur ? parseTime(ttMeta.dur) : (options.songDurationMs ?? 0);
	const lyricArray = insertInstrumentalBreaks(lyrics, songDurationMs, options.instrumentalGapMs);

	return { lyrics: lyricArray, isWordSynced, language };
}

export const TTMLParser: LyricParser = {
	detect(input: string): boolean {
		return isTtml(input);
	},
	// The duration is deliberately unused. `@braccato/provider-blyrics` calls this with one argument,
	// and a version that honoured the parameter would hand that call site a 0 song duration.
	parse(input: string, _duration = 0): Lyric[] {
		return parseTTMLContent(input).lyrics;
	},
	metadata(input: string): LyricMetadata {
		return { songwriters: songwritersOf(input) };
	},
};
