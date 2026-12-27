import type { Doc } from "./doc";
import { type Instance, type TemplateLine, isInstanceSpan } from "./group";
import { ownTimedTrack, retimedTrack } from "./group-template-line";
import type { LineTrack, LyricLine } from "./line";
import { isTimedSyllable } from "./line-track";
import type { PartSection } from "./part";
import { msFromSeconds } from "./time";
import { type TrackRule, checkSpan, isWarningRule } from "./validate-track";

// -- Types --------------------------------------------------------------------

type DocRule =
	| TrackRule
	| "duplicate-id"
	| "duplicate-line-id"
	| "duplicate-slot"
	| "track-order"
	| "span-and-syllable-times"
	| "unknown-agent"
	| "unknown-group"
	| "unknown-instance"
	| "unknown-slot"
	| "unknown-template-line"
	| "unknown-line"
	| "out-of-song";

interface DocFinding {
	// The node the finding is about: `line <id>`, `template <group>:<slot>`, `body <key>`, `instance <key>:<slot>`, ...
	node: string;
	rule: DocRule;
}

interface DocReport {
	errors: DocFinding[];
	warnings: DocFinding[];
}

interface DocValidationOptions {
	// Flattened instances are checked against it only when the song end is known.
	songEnd?: number;
}

// -- Times --------------------------------------------------------------------

// Template text is checked once. Its times are checked only where an instance places them.
// Compare whole-track spans in seconds and round only syllable times to milliseconds.
function trackFindings(
	track: LineTrack,
	node: string,
	report: DocReport,
	kind: "line" | "template" | "instance",
): void {
	const add = (rule: TrackRule) => (isWarningRule(rule) ? report.warnings : report.errors).push({ node, rule });
	if (kind !== "template" && track.begin !== undefined) checkSpan(track.begin, track.end, add);
	let previousEnd: number | undefined;
	track.syllables.forEach((syllable, index) => {
		if (kind !== "instance" && syllable.text === "") add("empty-text");
		if (kind !== "template" && isTimedSyllable(syllable)) {
			previousEnd = checkSpan(msFromSeconds(syllable.begin), msFromSeconds(syllable.end), add, previousEnd);
		}
		if (kind !== "instance" && index === track.syllables.length - 1 && syllable.joinsNext) add("last-joins-next");
	});
}

function placedTracks(tracks: readonly LineTrack[], { ownTiming, at }: Instance): readonly LineTrack[] {
	if (ownTiming) return tracks.map((track) => ownTimedTrack(track, ownTiming));
	return at === undefined ? [] : tracks.map((track) => retimedTrack(track, at));
}

// The latest end of any finite time, for the song end check.
function latestEnd(track: LineTrack): number {
	let latest = track.begin !== undefined && Number.isFinite(track.end) ? track.end : Number.NEGATIVE_INFINITY;
	track.syllables.forEach((syllable) => {
		if (isTimedSyllable(syllable) && Number.isFinite(syllable.end)) latest = Math.max(latest, syllable.end);
	});
	return latest;
}

// -- Lines --------------------------------------------------------------------

// Ids, track order, the track span rule and agents; times too unless the line is a template.
function lineFindings(
	line: LyricLine,
	node: string,
	agentIds: ReadonlySet<string>,
	report: DocReport,
	isTemplate = false,
): void {
	const ids = new Set<string>();
	const fail = (rule: DocRule) => report.errors.push({ node, rule });
	const checkId = (id: string) => {
		if (ids.has(id)) fail("duplicate-id");
		ids.add(id);
	};
	for (const track of line.tracks) checkId(track?.id);
	line.tracks.forEach((track) => track.syllables.forEach((syllable) => checkId(syllable.id)));
	line.tracks.forEach((track, index) => {
		if (track.role !== (index === 0 ? "main" : "bg") || index > 1) fail("track-order");
		if (track.begin !== undefined && track.syllables.some(isTimedSyllable)) fail("span-and-syllable-times");
		trackFindings(track, node, report, isTemplate ? "template" : "line");
		if (track.role === "main" && !agentIds.has(track.agentId)) fail("unknown-agent");
	});
}

// -- Instances ----------------------------------------------------------------

interface BodyWalk {
	doc: Doc;
	report: DocReport;
	templateLines: ReadonlyMap<string, ReadonlyMap<number, TemplateLine>>;
	placedSlots: Map<string, Set<number>>;
	latestEndByInstance?: Map<string, number>;
}

// One instance span of the body: each slot is placed once and flattens to a replaced or a template line, whose
// placed times are checked where they land.
function spanFindings(key: string, slots: readonly number[], walk: BodyWalk): void {
	const { doc, report } = walk;
	const node = `body ${key}`;
	const instance = doc.instances[key];
	if (!instance) {
		report.errors.push({ node, rule: "unknown-instance" });
		return;
	}
	const placedSlots = walk.placedSlots.get(key) ?? new Set<number>();
	walk.placedSlots.set(key, placedSlots);
	for (const slot of slots) {
		if (placedSlots.has(slot)) report.errors.push({ node, rule: "duplicate-slot" });
		placedSlots.add(slot);
		if (instance.lineIds[slot] === undefined) {
			report.errors.push({ node, rule: "unknown-slot" });
			continue;
		}
		const replaced = instance.replaced?.[slot];
		const template = replaced ? undefined : walk.templateLines.get(instance.groupId)?.get(slot);
		if (!replaced && !template) {
			report.errors.push({ node, rule: "unknown-template-line" });
			continue;
		}
		const tracks = replaced ? replaced.tracks : placedTracks(template?.tracks ?? [], instance);
		if (template) {
			for (const track of tracks) trackFindings(track, `instance ${key}:${slot}`, report, "instance");
		}
		if (walk.latestEndByInstance) {
			const latest = walk.latestEndByInstance.get(key) ?? Number.NEGATIVE_INFINITY;
			walk.latestEndByInstance.set(key, Math.max(latest, ...tracks.map(latestEnd)));
		}
	}
}

// -- Validation ---------------------------------------------------------------

function missingLine(section: PartSection, lineIds: ReadonlySet<string>): boolean {
	for (const id of section.lineIds) if (!lineIds.has(id)) return true;
	return section.sections?.some((child) => missingLine(child, lineIds)) ?? false;
}

// Unique ids, the track span rule, ordered spans (as warnings), flattened instances inside the song when its end is
// known, and references that resolve.
function validateDoc(doc: Doc, { songEnd }: DocValidationOptions = {}): DocReport {
	const report: DocReport = { errors: [], warnings: [] };
	const agentIds = new Set(doc.agents.map((agent) => agent.id));
	const groupIds = new Set(doc.groups.map((group) => group.id));
	const lineIds = new Set<string>();
	const seeLineId = (id: string, node: string) => {
		if (lineIds.has(id)) report.errors.push({ node, rule: "duplicate-line-id" });
		lineIds.add(id);
	};
	const walk: BodyWalk = {
		doc,
		report,
		templateLines: new Map(
			Object.entries(doc.templates).map(([groupId, lines]) => [
				groupId,
				new Map(lines.map((line) => [line.slot, line])),
			]),
		),
		placedSlots: new Map(),
		latestEndByInstance: songEnd === undefined ? undefined : new Map(),
	};
	for (const item of doc.body) {
		if (isInstanceSpan(item)) {
			spanFindings(item.key, item.slots, walk);
			continue;
		}
		const node = `line ${item.id}`;
		lineFindings(item, node, agentIds, report);
		seeLineId(item.id, node);
		if (item.groupId !== undefined && !groupIds.has(item.groupId)) report.errors.push({ node, rule: "unknown-group" });
	}
	for (const [groupId, template] of Object.entries(doc.templates)) {
		if (!groupIds.has(groupId)) report.errors.push({ node: `template ${groupId}`, rule: "unknown-group" });
		for (const line of template) lineFindings(line, `template ${groupId}:${line.slot}`, agentIds, report, true);
	}
	for (const [key, instance] of Object.entries(doc.instances)) {
		const node = `instance ${key}`;
		for (const id of Object.values(instance.lineIds)) seeLineId(id, node);
		for (const [slot, line] of Object.entries(instance.replaced ?? {}))
			lineFindings(line, `${node}:${slot}`, agentIds, report);
		if (!groupIds.has(instance.groupId)) report.errors.push({ node, rule: "unknown-group" });
		const latest = walk.latestEndByInstance?.get(key);
		if (songEnd !== undefined && latest !== undefined && msFromSeconds(latest) > msFromSeconds(songEnd)) {
			report.errors.push({ node, rule: "out-of-song" });
		}
	}
	for (const part of doc.parts) {
		if (missingLine(part, lineIds)) report.errors.push({ node: `part ${part.id}`, rule: "unknown-line" });
	}
	return report;
}

// -- Exports ------------------------------------------------------------------

export { validateDoc };
