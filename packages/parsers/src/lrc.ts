import { isCreditLine, songwritersInCreditLine, splitCreditNames, uniqueNames } from "./credits.js";
import { isLrc } from "./formatPredicates.js";
import { type InstrumentalBreakOptions, insertInstrumentalBreaks } from "./instrumentalBreaks.js";
import type { Lyric, LyricMetadata, LyricParser, LyricPart } from "./types.js";

const POSSIBLE_ID_TAGS = ["ti", "ar", "al", "au", "lr", "length", "by", "offset", "re", "tool", "ve", "#"];
// `au` is the song's author and `lr` its lyricist. `by` names whoever made the file, not a songwriter.
const SONGWRITER_ID_TAGS = ["au", "lr"];

const TIME_TAG_REGEX = /\[(\d+:\d+\.\d+)\]/g;
const ENHANCED_WORD_REGEX = /<(\d+:\d+\.\d+)>/g;
const ID_TAG_REGEX = /^\[([a-z]+):(.*)\]$/;
// Skip timing and [bg:] colons when looking for a credit role.
const CREDIT_SEPARATOR = /(?<!\d|\[bg)[:：]/;
// LySy enhanced LRC encodes background vocals as a trailing [bg:...] group. The [bg:] marker is
// format and comes off; whatever the source wrote inside, parens included, passes through untouched.
const BG_MARKER_REGEX = /\[bg:(.*)\]\s*$/;
// A timed line with no words, or only music notes, marks where the line before it stops.
const GAP_MARKER_REGEX = /^[\s♪♫♬♩🎵🎶]*$/u;

// Both timestamp patterns capture only minutes:seconds.fraction.
function parseTime(stamp: string): number {
	const minutes = Number.parseInt(stamp, 10);
	const seconds = Number.parseFloat(stamp.slice(stamp.indexOf(":") + 1));
	return Math.round(minutes * 60 * 1000 + seconds * 1000);
}

function parseWords(text: string): { words: string; parts?: LyricPart[]; closedAt?: number } | null {
	const bg = text.endsWith("]") ? text.match(BG_MARKER_REGEX) : null;
	const lead = bg ? text.slice(0, bg.index) : text;
	if (!text.includes("<")) {
		if (CREDIT_SEPARATOR.test(lead) && isCreditLine(lead)) return null;
		return { words: bg ? (lead + bg[1]).trim() : lead };
	}

	const leadFragments = lead.split(ENHANCED_WORD_REGEX);
	// Some sources wrap each word with paired <ts>, separated by whitespace-only "gap" fragments.
	const paired = leadFragments.some(
		(f, i) => i % 2 === 0 && i > 0 && i < leadFragments.length - 1 && f.length > 0 && f.trim() === "",
	);
	const parts: LyricPart[] = [];
	let words = "";
	const consume = (fragments: string[], isBackground: boolean) => {
		for (let i = 0; i < fragments.length; i++) {
			const previous = parts[parts.length - 1];
			const raw = fragments[i];
			if (i % 2 === 1) {
				const startTimeMs = parseTime(raw);
				if (previous) previous.durationMs = startTimeMs - previous.startTimeMs;
				parts.push({ startTimeMs, words: "", durationMs: 0, isBackground });
			} else {
				const fragment = paired && raw ? raw.trim() || " " : raw;
				words += fragment;
				if (previous) previous.words += fragment;
			}
		}
	};
	consume(leadFragments, false);
	if (CREDIT_SEPARATOR.test(words) && isCreditLine(paired ? lead.replace(ENHANCED_WORD_REGEX, "") : words)) return null;
	const leadEnd = parts.length - 1;
	if (bg) consume(bg[1].split(ENHANCED_WORD_REGEX), true);

	// Untimed background text can land on the lead's last part, so only now can an empty
	// trailing timestamp be read as a closing time. A closed line ends at the later closing.
	let closedAt: number | undefined;
	const last = parts[parts.length - 1];
	if (last && !last.words.trim()) {
		closedAt = last.startTimeMs;
		parts.pop();
	}
	const leadLast = parts[leadEnd];
	if (leadLast && !leadLast.words.trim()) {
		if (closedAt !== undefined) closedAt = Math.max(closedAt, leadLast.startTimeMs);
		parts.splice(leadEnd, 1);
	}
	return { words: words.trim(), parts: parts.length ? parts : undefined, closedAt };
}

/**
 * Parse an LRC document, plain or enhanced, into lines with optional word level parts.
 *
 * Timings are returned as the document states them. `LRCParser.parse` runs `lrcFixers` over the
 * result afterwards, which is right for word-by-word LRC with paired timestamps and wrong for sources whose
 * timings are already clean, so callers that know their source can stay on this function.
 *
 * Blank lines are not lyrics. Each one ends the line before it, and the silences that leaves, along
 * with any before the first line or after a line's closing timestamp, become instrumental lines on
 * the same terms as the TTML gap fill.
 */
export function parseLRC(lrcText: string, songDurationMs: number, options: InstrumentalBreakOptions = {}): Lyric[] {
	const lines = lrcText.split("\n");
	const entries: Lyric[] = [];
	let offsetMs = 0;

	for (const rawLine of lines) {
		const line = rawLine.trim();

		const idTagMatch = line.match(ID_TAG_REGEX);
		if (idTagMatch && POSSIBLE_ID_TAGS.includes(idTagMatch[1])) {
			if (idTagMatch[1] === "offset") offsetMs = Number(idTagMatch[2]) * 1000 || 0;
			continue;
		}

		// Tracked as the tags are read rather than spread into Math.min afterwards, which a line with
		// enough of them turns into a call with more arguments than the stack holds.
		let lineStartTime = Number.POSITIVE_INFINITY;
		let lineEndTime = Number.NEGATIVE_INFINITY;
		let timeTagCount = 0;
		let text = "";
		let from = 0;
		for (let match = TIME_TAG_REGEX.exec(line); match; match = TIME_TAG_REGEX.exec(line)) {
			const time = parseTime(match[1]);
			if (time < lineStartTime) lineStartTime = time;
			if (time > lineEndTime) lineEndTime = time;
			timeTagCount++;
			text += line.slice(from, match.index);
			from = TIME_TAG_REGEX.lastIndex;
		}
		if (!timeTagCount) continue;

		const parsed = parseWords((text + line.slice(from)).trim());
		if (!parsed) continue;
		const { words, parts, closedAt } = parsed;
		const end = closedAt ?? (timeTagCount > 1 ? lineEndTime : undefined);
		const last = parts?.[parts.length - 1];
		if (end !== undefined && last?.durationMs === 0) last.durationMs = Math.max(end - last.startTimeMs, 0);
		entries.push({
			startTimeMs: lineStartTime,
			words: GAP_MARKER_REGEX.test(words) ? "" : words,
			// Only lines without a stated end need a duration from the next line.
			durationMs: end === undefined ? -1 : Math.max(end - lineStartTime, 0),
			parts,
		});
	}

	entries.sort((a, b) => a.startTimeMs - b.startTimeMs);
	// Blank entries still close the preceding line. Compact the array only as we pass them.
	let sung = 0;
	for (let i = 0; i < entries.length; i++) {
		const lyric = entries[i];
		if (!lyric.words) continue;
		if (lyric.durationMs < 0) {
			const next = entries[i + 1];
			const lastPart = lyric.parts?.[lyric.parts.length - 1];
			let end = next?.startTimeMs ?? songDurationMs;
			if (lastPart && (next || end > lastPart.startTimeMs)) {
				lastPart.durationMs = Math.max(end - lastPart.startTimeMs, 0);
			}
			if (next && lyric.parts) for (const part of lyric.parts) end = Math.max(end, part.startTimeMs);
			lyric.durationMs = Math.max(end || 0, lyric.startTimeMs) - lyric.startTimeMs;
		}
		if (offsetMs) {
			lyric.startTimeMs -= offsetMs;
			if (lyric.parts) for (const part of lyric.parts) part.startTimeMs -= offsetMs;
		}
		entries[sung++] = lyric;
	}

	entries.length = sung;
	return insertInstrumentalBreaks(entries, songDurationMs, options.instrumentalGapMs);
}

export function lrcFixers(lyrics: Lyric[]): void {
	for (const { parts } of lyrics) {
		if (!parts) continue;
		for (let i = 1; i < parts.length; i++) {
			const gap = parts[i];
			const prev = parts[i - 1];
			if (gap.words !== " " || prev.words === " ") continue;
			const duration = gap.durationMs;
			if (Math.abs(duration - prev.durationMs) <= 15 || duration <= 100) {
				prev.durationMs += duration;
				gap.durationMs -= duration;
				gap.startTimeMs += duration;
			}
		}
	}

	let shortDurationCount = 0;
	let durationCount = 0;
	for (const { parts } of lyrics) {
		if (!parts) continue;
		for (let i = 0; i < parts.length - 2; i++) {
			if (parts[i].words === " ") continue;
			if (parts[i].durationMs <= 100) shortDurationCount++;
			durationCount++;
		}
	}
	if (shortDurationCount * 2 <= durationCount) return;

	for (let i = 0; i < lyrics.length; i++) {
		const { parts, startTimeMs, durationMs } = lyrics[i];
		if (!parts) continue;
		for (let j = 0; j < parts.length; j++) {
			const part = parts[j];
			if (part.words !== " " && part.durationMs <= 400) {
				const next = parts[j + 1] ?? lyrics[i + 1]?.parts?.[0];
				if (!next) {
					part.durationMs = Math.max(part.durationMs, 300);
				} else if (next.words === " ") {
					part.durationMs += next.durationMs;
					next.startTimeMs += next.durationMs;
					next.durationMs = 0;
				} else {
					part.durationMs = next.startTimeMs - part.startTimeMs;
				}

				// A word does not stretch across the gap to the next line.
				const end = startTimeMs + durationMs;
				if (j === parts.length - 1 && durationMs > 0 && end > part.startTimeMs) {
					part.durationMs = Math.min(part.durationMs, end - part.startTimeMs);
				}
			}
		}
	}
}

export const LRCParser: LyricParser = {
	detect(input: string): boolean {
		return isLrc(input);
	},
	parse(input: string, duration = 0): Lyric[] {
		const lyrics = parseLRC(input, duration);
		lrcFixers(lyrics);
		return lyrics;
	},
	metadata(input: string): LyricMetadata {
		const names: string[] = [];
		for (const rawLine of input.split("\n")) {
			if (!CREDIT_SEPARATOR.test(rawLine)) continue;
			const line = rawLine.trim();
			const idTagMatch = line.match(ID_TAG_REGEX);
			if (idTagMatch && SONGWRITER_ID_TAGS.includes(idTagMatch[1])) names.push(...splitCreditNames(idTagMatch[2]));
			else {
				const text = line.replace(TIME_TAG_REGEX, "");
				if (text !== line) {
					names.push(...songwritersInCreditLine(text.replace(BG_MARKER_REGEX, "").replace(ENHANCED_WORD_REGEX, "")));
				}
			}
		}
		return { songwriters: uniqueNames(names) };
	},
};
