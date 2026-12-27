import type { Agent, AgentType } from "../agent";
import { placeholderAgentName } from "../agent-placeholder-name";
import type { LinkGroup } from "../group";
import type { LyricLine } from "../line";
import { lineFromFields } from "../line-from-fields";
import { hasAnyTiming } from "../line-predicates";
import type { ProjectMetadata } from "../metadata";
import { type ParseResult, generateLineId } from "../parse-result";
import { isEmptyDocPassthrough } from "../passthrough";
import { normalizeLanguageTag } from "../project-language";
import { fromComposerMeta } from "../project-metadata-ttml";
import type { WordTiming } from "../word-timing";
import { parseTtmlAlternates, withInlineAlternates } from "./alternates-read";
import { COMPOSER_NAMESPACES } from "./composer-namespace";
import { MAIN_BEGIN_ATTRIBUTE, MAIN_END_ATTRIBUTE, MAIN_UNTIMED_ATTRIBUTE } from "./main-span";
import { backgroundOf, paragraphKey, ttmlElements, withTtmlIndex } from "./modelled";
import { partsFromDivs } from "./parts-read";
import { docPassthrough, withAgentCapture, withParagraphCapture } from "./passthrough-read";
import { extractTimedWords, parseTtmlDocument } from "./read-helpers";
import { parseTtmlTimestamp } from "./timestamp";
import {
	type BackgroundSpan,
	type UntimedLyric,
	lineSyncedBackground,
	timedTrackText,
	untimedBackgroundSpan,
	untimedTrackAnchors,
	withUntimedSpans,
} from "./untimed-read";
import type { XmlReadDocument, XmlReadElement } from "./xml-read-tree";

// -- Helpers ------------------------------------------------------------------

function getComposerAttribute(el: XmlReadElement, name: string): string | null {
	const prefixed = el.getAttribute(`composer:${name}`);
	if (prefixed !== null) return prefixed;
	for (const ns of COMPOSER_NAMESPACES) {
		const value = el.getAttributeNS(ns, name);
		if (value !== null) return value;
	}
	return null;
}

// The span of a main track read as text: none if marked untimed, the one Composer wrote apart, else the `<p>` times.
function untimedMainSpan(p: XmlReadElement, begin: number, end: number): { begin?: number; end?: number } {
	if (getComposerAttribute(p, MAIN_UNTIMED_ATTRIBUTE) === "true") return {};
	const mainBegin = getComposerAttribute(p, MAIN_BEGIN_ATTRIBUTE);
	const mainEnd = getComposerAttribute(p, MAIN_END_ATTRIBUTE);
	if (mainBegin !== null && mainEnd !== null) {
		const ownBegin = parseTtmlTimestamp(mainBegin);
		const ownEnd = parseTtmlTimestamp(mainEnd);
		if (Number.isFinite(ownBegin) && Number.isFinite(ownEnd) && ownBegin <= ownEnd) {
			return { begin: ownBegin, end: ownEnd };
		}
	}
	return {
		begin: p.hasAttribute("begin") && Number.isFinite(begin) ? begin : undefined,
		end: p.hasAttribute("end") && Number.isFinite(end) ? end : undefined,
	};
}

// -- TTML Parser --------------------------------------------------------------

function parseTtml(content: string, splitChar: string, _fallbackDuration?: number): ParseResult {
	const parsed = parseTtmlDocument(content);
	if (!parsed.ok) {
		return { lines: [], metadata: {}, hasTimingData: false, issues: [{ line: 1, text: "", reason: "empty-document" }] };
	}
	return withTtmlIndex(parsed.doc, () => readTtml(parsed.doc, splitChar));
}

function readTtml(doc: XmlReadDocument, splitChar: string): ParseResult {
	const metadata: Partial<ProjectMetadata> = {};
	const lines: LyricLine[] = [];
	const lineIndexByKey = new Map<string, number>();
	const lineKeys: (string | undefined)[] = [];
	const lineByParagraph = new Map<XmlReadElement, LyricLine>();

	const { candidates, paragraphs } = ttmlElements(doc);
	const named = (name: string) => candidates.filter((el) => el.tagName === name);
	const composerElements = (name: string) =>
		named(`composer:${name}`).concat(
			COMPOSER_NAMESPACES.flatMap((ns) => candidates.filter((el) => el.localName === name && el.namespaceURI === ns)),
		);
	const title = named("title")[0]?.textContent || named("ttm:title")[0]?.textContent;
	if (title) metadata.title = title;

	const documentLanguage = normalizeLanguageTag(doc.documentElement.getAttribute("xml:lang") ?? "");
	if (documentLanguage) metadata.language = documentLanguage;

	const amllMetaEls = named("amll:meta");
	const metaEls = [...new Set([...composerElements("meta"), ...amllMetaEls])];
	Object.assign(
		metadata,
		fromComposerMeta(
			metaEls.map((el) => ({ key: el.getAttribute("key") ?? "", value: el.getAttribute("value") ?? "" })),
		),
	);

	const artistEl = candidates.find((el) => el.getAttribute("type") === "artist");
	if (!metadata.artists && artistEl?.textContent) metadata.artists = [artistEl.textContent];

	const albumEl = candidates.find((el) => el.getAttribute("type") === "album");
	if (!metadata.album && albumEl?.textContent) metadata.album = albumEl.textContent;

	// Extract agents from metadata
	const agents: Agent[] = [];
	for (const el of named("ttm:agent")) {
		const id = el.getAttribute("xml:id");
		const type = (el.getAttribute("type") as AgentType) || "person";
		const nameEl = el.children.find((child) => child.tagName === "ttm:name");
		const name = nameEl?.textContent || placeholderAgentName(agents.length);
		if (id) {
			agents.push(withAgentCapture({ id, type, name }, el, nameEl));
		}
	}

	// Parse composer:groups registry
	const groups: LinkGroup[] = [];
	const seenGroupIds = new Set<string>();
	for (const el of composerElements("group")) {
		const id = el.getAttribute("id");
		if (!id || seenGroupIds.has(id)) continue;
		seenGroupIds.add(id);
		const label = el.getAttribute("label") ?? "Group";
		const color = el.getAttribute("color") ?? "#9ca3af";
		const versionStr = el.getAttribute("templateVersion");
		const templateVersion = versionStr ? Number.parseInt(versionStr, 10) || 1 : 1;
		const ownTimingInstances = (el.getAttribute("ownTimingInstances") ?? "")
			.split(",")
			.filter((part) => part.trim() !== "")
			.map(Number)
			.filter((instanceIdx) => Number.isInteger(instanceIdx) && instanceIdx >= 0);
		groups.push({
			id,
			label,
			color,
			templateVersion,
			...(el.getAttribute("sharesTiming") === "true" ? { sharesTiming: true as const } : {}),
			...(ownTimingInstances.length ? { ownTimingInstances } : {}),
		});
	}

	for (const p of paragraphs) {
		const begin = parseTtmlTimestamp(p.getAttribute("begin") ?? "");
		const end = parseTtmlTimestamp(p.getAttribute("end") ?? "");
		const agentId = p.getAttribute("ttm:agent")?.replace("#", "") ?? "v1";
		const lineKey = paragraphKey(p);

		const rawGroupId = getComposerAttribute(p, "groupId");
		const knownGroupId = rawGroupId && seenGroupIds.has(rawGroupId) ? rawGroupId : null;
		if (rawGroupId && !knownGroupId) {
			console.warn(`[Composer] TTML <p> references unknown groupId="${rawGroupId}"; treating line as standalone.`);
		}
		const groupFields = knownGroupId
			? {
					groupId: knownGroupId,
					instanceIdx: Number.parseInt(getComposerAttribute(p, "instanceIdx") ?? "", 10) || 0,
					templateLineIdx: Number.parseInt(getComposerAttribute(p, "templateLineIdx") ?? "", 10) || 0,
					...(getComposerAttribute(p, "detached") === "true" ? { detached: true } : {}),
				}
			: {};

		const bgContainer = backgroundOf(p) ?? null;

		let backgroundText: string | undefined;
		let backgroundWords: WordTiming[] | undefined;
		let untimedBackground: UntimedLyric | undefined;
		let backgroundSpan: BackgroundSpan = {};
		// With no timed words the untimed rest is the whole track, including its kept spans.
		const main = timedTrackText(extractTimedWords(p, bgContainer), p, splitChar);
		const { words, rest: untimedMain } = main;

		if (bgContainer) {
			const timedBackground = timedTrackText(extractTimedWords(bgContainer, null), bgContainer, splitChar);
			const lineSynced = lineSyncedBackground(bgContainer, timedBackground, splitChar);
			backgroundWords = lineSynced ? undefined : timedBackground.words;
			if (lineSynced) {
				({ lyric: untimedBackground, span: backgroundSpan } = lineSynced);
				backgroundText = untimedBackground.text;
			} else if (timedBackground.words.length > 0) {
				({ text: backgroundText, rest: untimedBackground } = timedBackground);
			} else {
				untimedBackground = timedBackground.rest;
				backgroundText = untimedBackground.text || undefined;
				backgroundSpan = untimedBackgroundSpan(bgContainer, begin, end, words.length === 0);
			}
		}

		// Imported background is authored content (not auto-extracted by this app);
		// stamp it manual so a later re-paste of parenthesised lyrics does not
		// double it, and so the provenance triple stays coherent.
		const backgroundTextSource: "manual" | undefined =
			backgroundText || (backgroundWords && backgroundWords.length > 0) ? "manual" : undefined;

		if (words.length === 0 && !untimedMain.text) continue;
		const line = lineFromFields(
			{
				id: generateLineId(),
				text: words.length > 0 ? main.text : untimedMain.text,
				agentId,
				...(words.length > 0 ? { words } : untimedMainSpan(p, begin, end)),
				backgroundText,
				backgroundWords,
				backgroundTextSource,
				...backgroundSpan,
				...groupFields,
			},
			splitChar,
		);
		const captured = withUntimedSpans(line, untimedMain, untimedBackground, splitChar);
		const anchors = untimedTrackAnchors(captured, untimedMain, untimedBackground, splitChar);
		const parsedLine = withInlineAlternates(
			withParagraphCapture(captured, p, bgContainer, anchors),
			p,
			bgContainer,
			splitChar,
		);
		lines.push(parsedLine);
		lineByParagraph.set(p, parsedLine);
		lineKeys.push(lineKey ?? undefined);
		if (lineKey && !lineIndexByKey.has(lineKey)) lineIndexByKey.set(lineKey, lines.length - 1);
	}

	parseTtmlAlternates(doc, lines, lineIndexByKey, splitChar);
	const parts = partsFromDivs(doc, lineByParagraph, splitChar);
	const passthrough = docPassthrough(doc, lineByParagraph);

	return {
		lines,
		metadata,
		hasTimingData: lines.some(hasAnyTiming),
		agents: agents.length > 0 ? agents : undefined,
		groups: groups.length > 0 ? groups : undefined,
		lineKeys,
		madeInAmllTool: amllMetaEls.length > 0,
		issues: [],
		...(parts.length > 0 && { parts }),
		...(!isEmptyDocPassthrough(passthrough) && { passthrough }),
	};
}

// -- Exports ------------------------------------------------------------------

export { parseTtml };
