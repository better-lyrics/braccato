import { isCreditRole, songwritersInCreditLine, uniqueNames } from "./credits.js";
import { isQrc } from "./formatPredicates.js";
import { insertInstrumentalBreaks } from "./instrumentalBreaks.js";
import { stringSimilarity } from "./stringSimilarity.js";
import type { Lyric, LyricMetadata, LyricParser, LyricPart } from "./types.js";

/** Song metadata, used to drop opening lines that only echo the title or the artist. */
export interface QrcMetadata {
	title?: string;
	artist?: string;
}

// -- Line/Word Time Parsing --------------------------

const TIMING_TOKEN_REGEX = /\((\d+),(\d+)\)/g;

/**
 * Only the timing tokens are matched; each syllable is the span of text between the end of the
 * previous token and the start of this one. Capturing that text in the pattern instead costs either
 * correctness or time: a lazy `.*?` backtracks over the whole line from every start position when a
 * line holds unmatched brackets, and a `[^(]*` that avoids the backtracking cannot read a syllable
 * with a bracket in it. Reading the span keeps both.
 */
function parseLine(src: string): Lyric | null {
	if (src[0] !== "[") return null;
	const close = src.indexOf("]");
	if (close === -1) return null;
	const comma = src.indexOf(",", 1);
	if (comma === -1 || comma > close) return null;
	const startTimeMs = Number.parseInt(src.slice(1, comma), 10);
	const durationMs = Number.parseInt(src.slice(comma + 1, close), 10);
	if (Number.isNaN(startTimeMs) || Number.isNaN(durationMs)) return null;

	const parts: LyricPart[] = [];
	let words = "";
	let from = close + 1;
	TIMING_TOKEN_REGEX.lastIndex = from;
	for (let match = TIMING_TOKEN_REGEX.exec(src); match; match = TIMING_TOKEN_REGEX.exec(src)) {
		const text = src.slice(from, match.index);
		words += text;
		parts.push({
			startTimeMs: Number.parseInt(match[1], 10),
			words: text,
			durationMs: Number.parseInt(match[2], 10),
		});
		from = TIMING_TOKEN_REGEX.lastIndex;
	}

	return { startTimeMs, words, durationMs, parts: parts.length ? parts : undefined, agent: undefined };
}

// -- Singer/Agent Detection --------------------------

interface AgentsCtx {
	aliases: Record<string, string>;
	nextVoiceId: number;
	currentSinger: string | null;
}

function assignAgent(singerName: string, line: Lyric, ctx: AgentsCtx): void {
	if (!ctx.aliases[singerName]) {
		const upper = singerName.toUpperCase();
		const type = upper === "合" || upper === "ALL" || upper === "合唱" ? "group" : "person";
		ctx.aliases[singerName] = type === "group" ? "v1000" : `v${ctx.nextVoiceId++}`;
	}
	ctx.currentSinger = ctx.aliases[singerName];
	line.agent = ctx.currentSinger;
}

const NON_WORD_REGEX = /[^a-z0-9　-鿿가-힯]/g;

function extractSinger(line: Lyric, ctx: AgentsCtx, isFirstFewLines: boolean, metadata?: QrcMetadata): boolean {
	if (ctx.currentSinger) line.agent = ctx.currentSinger;
	const parts = line.parts;
	if (!parts) return true;

	// Drop lines near the start that echo title/artist
	if (isFirstFewLines) {
		if (metadata && (metadata.title || metadata.artist)) {
			const norm = (s: string) => s.toLowerCase().replace(NON_WORD_REGEX, "");
			const text = norm(line.words);
			const title = norm(metadata.title ?? "");
			const artist = norm(metadata.artist ?? "");

			if (title && text.includes(title) && artist && text.includes(artist)) return false;
			if (title && text.includes(title) && !artist && text.length < title.length + 15) return false;
			if (artist && text === artist) return false;

			const ref = `${metadata.title ?? ""} ${metadata.artist ?? ""}`;
			if (stringSimilarity(line.words, ref) > 0.5) return false;
		}

		if (parts.length > 2 && parts.every((part) => Math.abs(part.durationMs - parts[0].durationMs) < 10)) return false;
	}

	const colon = line.words.search(/[:：]/);
	if (colon <= 0) return true;

	// A singer prefix can span syllables. Stop looking after 40 characters without a colon.
	let index = 0;
	let start = 0;
	while (start + parts[index].words.length <= colon) {
		start += parts[index++].words.length;
		if (start > 40) return true;
	}

	const name = line.words.slice(0, colon).trim();
	if (isCreditRole(name)) return false;
	const syllable = parts[index];
	const remainder = syllable.words.slice(colon - start + 1).trimStart();
	if (name.length > (remainder ? 20 : 30)) return true;

	// Strip only the prefix from the joined line, preserving later syllables and their spacing.
	line.words = line.words.slice(start + syllable.words.length - remainder.length);
	if (remainder) syllable.words = remainder;
	else index++;
	assignAgent(name, line, ctx);
	line.parts = index < parts.length ? parts.slice(index) : undefined;
	if (line.parts) {
		const first = line.parts[0];
		const last = line.parts[line.parts.length - 1];
		line.startTimeMs = first.startTimeMs;
		line.durationMs = last.startTimeMs + last.durationMs - first.startTimeMs;
	}
	return true;
}

// -- Envelope --------------------------

const LYRIC_CONTENT_REGEX = /LyricContent="([\s\S]*?)"\s*(?:\/?>|[a-zA-Z]+=)/;

/**
 * QQ Music serves QRC inside an XML envelope with the body hidden in a `LyricContent` attribute.
 * A bare body is passed through untouched, since that is what a caller holding an already unwrapped
 * document has.
 */
function unwrapEnvelope(qrcXml: string): string {
	const attrMatch = qrcXml.match(LYRIC_CONTENT_REGEX);
	if (!attrMatch) return qrcXml;
	return attrMatch[1].replace(/&quot;/g, '"').replace(/&amp;/g, "&");
}

// -- Main Parser --------------------------

/**
 * Parse a QRC document, either the `<QrcInfos>` envelope QQ Music returns or a bare QRC body.
 *
 * `metadata` is optional and only used to drop opening lines that echo the song title or artist,
 * which QQ Music routinely prepends to a lyric body.
 */
export function parseQRC(qrcXml: string, songDurationMs: number, metadata?: QrcMetadata): Lyric[] {
	if (!qrcXml) return [];

	const lyrics: Lyric[] = [];
	const agentsCtx: AgentsCtx = { aliases: Object.create(null), nextVoiceId: 1, currentSinger: null };
	for (const raw of unwrapEnvelope(qrcXml).split("\n")) {
		const line = parseLine(raw.trim());
		if (line && extractSinger(line, agentsCtx, lyrics.length < 5, metadata)) lyrics.push(line);
	}

	// Take missing durations from the next retained line, after removing singer prefixes and credits.
	for (let i = 0; i < lyrics.length; i++) {
		const line = lyrics[i];
		const next = lyrics[i + 1];
		const last = line.parts?.[line.parts.length - 1];
		if (line.durationMs === 0) {
			line.durationMs = next ? Math.max(next.startTimeMs - line.startTimeMs, 0) : songDurationMs - line.startTimeMs;
		}
		if (last?.durationMs === 0) {
			last.durationMs = next ? Math.max(next.startTimeMs - last.startTimeMs, 0) : songDurationMs - last.startTimeMs;
		}
	}

	return insertInstrumentalBreaks(lyrics, songDurationMs);
}

function readSongwriters(qrcXml: string): string[] {
	const names: string[] = [];
	for (const raw of unwrapEnvelope(qrcXml).split("\n")) {
		if (!/[:：]/.test(raw)) continue;
		const line = parseLine(raw.trim());
		if (line) names.push(...songwritersInCreditLine(line.words));
	}
	return uniqueNames(names);
}

export const QRCParser: LyricParser = {
	detect(input: string): boolean {
		return isQrc(input);
	},
	parse(input: string, duration = 0): Lyric[] {
		return parseQRC(input, duration);
	},
	metadata(input: string): LyricMetadata {
		return { songwriters: input ? readSongwriters(input) : [] };
	},
};
