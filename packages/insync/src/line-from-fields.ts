import type { LineLanguages } from "./language";
import type { BackgroundSource, BackgroundTrack, LyricLine, MainTrack, Syllable, TrackTiming } from "./line";
import { groupFieldsOf } from "./line-group-fields";
import { textSyllables } from "./line-syllables-from-text";
import { trackText } from "./line-text";
import { backgroundTrack, isSpanTimed, mainTrack, timedSyllables } from "./line-track";
import { spacedText } from "./word-spaced-words";
import type { WordTiming } from "./word-timing";

// -- Types --------------------------------------------------------------------

// A line spelled the way version 3 records, links and parsers spell it: stored text, words and background fields.
interface LineFields {
	id: string;
	text: string;
	agentId: string;
	words?: WordTiming[];
	begin?: number;
	end?: number;
	backgroundText?: string;
	backgroundWords?: WordTiming[];
	backgroundTextSource?: BackgroundSource;
	// The span of a line-synced background; never written by version 3, which seeded words instead.
	backgroundBegin?: number;
	backgroundEnd?: number;
	languages?: LineLanguages;
	groupId?: string;
	instanceIdx?: number;
	templateLineIdx?: number;
	detached?: boolean;
}

// -- Untimed rest -------------------------------------------------------------

const LETTER = /[\p{L}\p{N}\p{M}]/u;
const TEXT_WORD = /\S+/g;

const wordCount = (text: string) => text.match(TEXT_WORD)?.length ?? 0;

const isLetter = (char: string | undefined) => char !== undefined && LETTER.test(char);

const folded = (text: string) => text.normalize("NFC").toLocaleLowerCase();

// The text after its first `count` words, with the space that leads into it.
function textAfterWords(text: string, count: number): string {
	let seen = 0;
	for (const { 0: token, index } of text.matchAll(TEXT_WORD)) {
		if (++seen === count) return text.slice(index + token.length);
	}
	return "";
}

// The text after the timed words, matched letter by letter (any case, any normal form) so split marks of any
// character and unmarked splits still line up. A load never drops or repeats text: words that cover as many text
// words as the text has leave only letters they did not spell, and words that do not spell the text keep the text
// words after theirs.
function untimedRest(text: string, words: readonly WordTiming[], splitChar: string): string {
	const spelled = spacedText(words);
	const compact = spelled.replace(/\s+/g, "");
	const letters = folded(compact);
	// A matching spelling that needs no normalization or case folding already covers all the tokens.
	if (spelled === text && letters === compact) return "";
	let at = 0;
	for (const { 0: original, index } of text.matchAll(TEXT_WORD)) {
		const token = folded(original);
		let offset = 0;
		for (; offset < token.length && at < letters.length; offset++) {
			const char = token[offset];
			if (letters[at] !== char) {
				if (!isLetter(char)) continue;
				while (at < letters.length && !isLetter(letters[at])) at++;
				if (letters[at] !== char) return textAfterWords(text, wordCount(spelled));
			}
			at++;
		}
		if (at < letters.length) continue;
		const remainder = original.normalize("NFC").slice(offset);
		const untimed = remainder + text.slice(index + original.length);
		if (!untimed.split(splitChar).join("").trim()) return "";
		if (!remainder.startsWith(splitChar) && !LETTER.test(untimed) && wordCount(text) <= wordCount(spelled)) return "";
		return isLetter(remainder[0]) ? splitChar + untimed : untimed;
	}
	return "";
}

function syllablesFromFields(text: string, words: readonly WordTiming[] | undefined, splitChar: string): Syllable[] {
	if (!words?.length) return textSyllables(text, splitChar);
	const syllables: Syllable[] = [...words];
	const rest = untimedRest(text, words, splitChar);
	if (!rest) return syllables;

	// A save cannot spell what joins the last timed word to the untimed rest, so the text decides it once on load.
	const last = words.length - 1;
	const closing = words[last];
	const space = rest.slice(0, rest.length - rest.trimStart().length);
	const joinsNext = space === "" && rest.startsWith(splitChar);
	const sep = closing.sep === "" ? space : closing.sep;
	if (closing.sep !== sep || closing.joinsNext !== joinsNext) syllables[last] = { ...closing, sep, joinsNext };
	for (const syllable of textSyllables(rest, splitChar)) syllables.push(syllable);
	return syllables;
}

// -- Tracks -------------------------------------------------------------------

function trackTiming(
	id: string,
	text: string,
	words: WordTiming[] | undefined,
	span: { begin?: number; end?: number },
	splitChar: string,
): TrackTiming {
	if (!words?.length && span.begin !== undefined && span.end !== undefined) {
		return { id, syllables: textSyllables(text, splitChar), begin: span.begin, end: span.end };
	}
	return { id, syllables: syllablesFromFields(text, words, splitChar) };
}

function mainTrackFromFields(fields: LineFields, splitChar: string): MainTrack {
	const timing = trackTiming(`${fields.id}:main`, fields.text, fields.words, fields, splitChar);
	return { ...timing, role: "main", agentId: fields.agentId };
}

function backgroundTrackFromFields(fields: LineFields, splitChar: string): BackgroundTrack | undefined {
	const { backgroundText, backgroundWords, backgroundTextSource } = fields;
	if (backgroundText === undefined && backgroundWords === undefined && backgroundTextSource === undefined) {
		return undefined;
	}
	const span = { begin: fields.backgroundBegin, end: fields.backgroundEnd };
	const timing = trackTiming(`${fields.id}:bg`, backgroundText ?? "", backgroundWords, span, splitChar);
	return {
		...timing,
		role: "bg",
		...(backgroundTextSource && { source: backgroundTextSource }),
	};
}

// -- Functions ----------------------------------------------------------------

// A line from flat fields: timed words first, then the untimed rest of the text. Words win over a line span.
function lineFromFields(fields: LineFields, splitChar: string): LyricLine {
	const main = mainTrackFromFields(fields, splitChar);
	const background = backgroundTrackFromFields(fields, splitChar);
	return {
		id: fields.id,
		tracks: background ? [main, background] : [main],
		...(fields.languages && { languages: fields.languages }),
		...groupFieldsOf(fields),
	};
}

// The line spelled as flat fields again: the text read from the syllables, the timed ones as words.
function fieldsOfLine(line: LyricLine, splitChar: string): LineFields {
	const main = mainTrack(line);
	const background = backgroundTrack(line);
	const words = timedSyllables(main);
	const backgroundWords = timedSyllables(background);
	return {
		id: line.id,
		text: trackText(main, splitChar),
		agentId: main.agentId,
		...(words.length > 0 && { words }),
		...(isSpanTimed(main) && { begin: main.begin, end: main.end }),
		...(background && {
			backgroundText: trackText(background, splitChar),
			...(backgroundWords.length > 0 && { backgroundWords }),
			...(background.source && { backgroundTextSource: background.source }),
			...(isSpanTimed(background) && { backgroundBegin: background.begin, backgroundEnd: background.end }),
		}),
		...(line.languages && { languages: line.languages }),
		...groupFieldsOf(line),
	};
}

// -- Exports ------------------------------------------------------------------

export type { LineFields };
export { fieldsOfLine, lineFromFields, syllablesFromFields, untimedRest };
