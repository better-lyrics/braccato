import {
	type Instance,
	type LinkGroup,
	type LyricDoc,
	type TemplateLine,
	instanceSlots,
	isInstanceSpan,
} from "./group";
import { sameSharedContent } from "./group-carried-line";
import { withCopiesInSong } from "./group-copies-in-song";
import { instanceSlotLine, templateBySlot } from "./group-flatten";
import { invertedIds, withLineIds } from "./group-line-ids";
import { offsetTimingFields } from "./group-offset-timing";
import { sharesTiming, timingChanged } from "./group-shared-timing";
import { fittedAnchor, lineContent, toTemplateLine } from "./group-template-line";
import { instanceBounds } from "./instance-bounds";
import { instanceKey } from "./instance-key";
import { type SlotLine, isSlotLine } from "./instance-predicates";
import type { LyricLine } from "./line";
import { memoByIdentity } from "./memo-by-identity";
import { lineLookup } from "./selection-resolve";

// -- Types --------------------------------------------------------------------

// A group's instance anchors by instance index, worked out the first time a fold asks for that group.
type InstanceAnchors = (groupId: string) => ReadonlyMap<number, number>;

interface CopyInput {
	doc: LyricDoc;
	before: readonly LyricLine[];
	after: LyricLine[];
	groups: readonly LinkGroup[];
	touched: readonly string[];
	anchors: InstanceAnchors;
	songEnd: number;
}

interface TemplateCopy {
	lines: LyricLine[];
	copiedGroupIds: string[];
	// Per group: the template the copies came from and the instance that wrote it.
	templates: Map<string, readonly TemplateLine[]>;
	sources: Map<string, number>;
	// A copy had to move onto another instance to stay in the song, so the edit cannot be copied.
	blocked?: true;
}

// -- Anchors ------------------------------------------------------------------

// An instance's anchor is where its template is placed. One on its own timing, or holding its own lines, anchors where
// its first line timed in both meets the template, else at its first time.
function instanceAnchor(doc: LyricDoc, instance: Instance): number | undefined {
	if (instance.at !== undefined) return instance.at;
	const template = templateBySlot(doc.templates[instance.groupId] ?? []);
	const slots = instanceSlots(instance).flatMap((slot) => {
		const content = instanceSlotLine(doc, instance, slot);
		const templateLine = template.get(slot);
		return content && templateLine && !content.detached ? [{ template: templateLine, content }] : [];
	});
	return fittedAnchor(slots) ?? instanceBounds(slots.map(({ content }) => content))?.begin;
}

const instancesByGroup = memoByIdentity((doc: LyricDoc) => {
	const byGroup = new Map<string, Instance[]>();
	for (const instance of Object.values(doc.instances)) {
		const instances = byGroup.get(instance.groupId);
		if (instances) instances.push(instance);
		else byGroup.set(instance.groupId, [instance]);
	}
	return byGroup;
});

function instanceAnchors(doc: LyricDoc): InstanceAnchors {
	const anchors = new Map<string, Map<number, number>>();
	return (groupId) => {
		const known = anchors.get(groupId);
		if (known) return known;
		const byIdx = new Map<number, number>();
		for (const instance of instancesByGroup(doc).get(groupId) ?? []) {
			const at = instanceAnchor(doc, instance);
			if (at !== undefined) byIdx.set(instance.idx, at);
		}
		anchors.set(groupId, byIdx);
		return byIdx;
	};
}

// -- Helpers ------------------------------------------------------------------

const slotKey = (groupId: string, idx: number, slot: number) => `${instanceKey(groupId, idx)}\u0000${slot}`;

function copySources(
	input: CopyInput,
	groups: ReadonlyMap<string, LinkGroup>,
	touched: ReadonlySet<string>,
): SlotLine[] {
	const before = lineLookup(input.before, touched.size);
	const after = lineLookup(input.after, touched.size);
	const sources: SlotLine[] = [];
	for (const id of touched) {
		const line = after(id);
		if (!isSlotLine(line) || !sharesTiming(groups.get(line.groupId), line.instanceIdx)) continue;
		if (timingChanged(before(id), line)) sources.push(line);
	}
	return sources;
}

// Instances in the order they first appear in the song.
function instanceOrder(doc: LyricDoc): Map<string, number> {
	const order = new Map<string, number>();
	for (const item of doc.body) if (isInstanceSpan(item) && !order.has(item.key)) order.set(item.key, order.size);
	return order;
}

function sourceTemplateLine(doc: LyricDoc, source: SlotLine, at: number): TemplateLine | undefined {
	const { groupId, instanceIdx, templateLineIdx: slot } = source;
	const instance = doc.instances[instanceKey(groupId, instanceIdx)];
	const lines = doc.templates[groupId] ?? [];
	const bySlot = templateBySlot(lines);
	const template = bySlot.size === lines.length ? bySlot.get(slot) : lines.find((line) => line.slot === slot);
	if (!instance || !template || instance.replaced?.[slot]) return undefined;
	const renames = invertedIds(instance.ids?.[slot] ?? {});
	return toTemplateLine(withLineIds(lineContent(source), template.id, renames), slot, at);
}

// -- Functions ----------------------------------------------------------------

// A timing edit in one shared instance is its group's template timing: it is written to the template, and every other
// shared instance takes the same timing and readings at its own anchor, on its own syllables. The first edited line of
// each template line wins, in song order. The edit itself is never changed: a copy with no room in the song moves
// until it fits, and when that lands it on another instance the copy is blocked, so the command is refused.
function copyThroughTemplate(input: CopyInput): TemplateCopy {
	const { doc, after, anchors } = input;
	const result: TemplateCopy = {
		lines: after,
		copiedGroupIds: [],
		templates: new Map(),
		sources: new Map(),
	};
	if (!input.groups.some((group) => group.sharesTiming)) return result;
	const groups = new Map(input.groups.map((group) => [group.id, group]));
	// An instance the command edited to other content than the source keeps its own edit.
	const touched = new Set(input.touched);
	const sources = copySources(input, groups, touched);
	if (!sources.length) return result;
	if (sources.length > 1) {
		const order = instanceOrder(doc);
		const rank = (line: SlotLine) => order.get(instanceKey(line.groupId, line.instanceIdx)) ?? order.size;
		sources.sort((a, b) => rank(a) - rank(b));
	}

	const indexBySlot = new Map<string, number>();
	after.forEach((line, index) => {
		if (isSlotLine(line)) indexBySlot.set(slotKey(line.groupId, line.instanceIdx, line.templateLineIdx), index);
	});
	const copied = new Set<string>();
	let lines = after;
	const copiedInstances = new Set<string>();
	const replacements = new Map<string, TemplateLine | undefined>();
	for (const source of sources) {
		const { groupId, instanceIdx, templateLineIdx: slot } = source;
		const claim = `${groupId}\u0000${slot}`;
		if (replacements.has(claim)) continue;
		const groupAnchors = anchors(groupId);
		const sourceAt = groupAnchors?.get(instanceIdx);
		const templateLine = sourceAt === undefined ? undefined : sourceTemplateLine(doc, source, sourceAt);
		replacements.set(claim, templateLine);
		if (sourceAt === undefined || !groupAnchors) continue;
		if (templateLine && !result.sources.has(groupId)) result.sources.set(groupId, instanceIdx);
		for (const [idx, at] of groupAnchors) {
			const index = indexBySlot.get(slotKey(groupId, idx, slot));
			if (idx === instanceIdx || index === undefined || !sharesTiming(groups.get(groupId), idx)) continue;
			const target = lines[index];
			if (touched.has(target.id) && !sameSharedContent(target, source)) continue;
			const updates = offsetTimingFields(source, at - sourceAt, target);
			const line = { ...target, ...updates };
			if (!timingChanged(target, line) && line.languages === target.languages) continue;
			if (!sameSharedContent(line, target)) continue;
			if (lines === after) lines = [...after];
			lines[index] = line;
			copied.add(groupId);
			copiedInstances.add(instanceKey(groupId, idx));
		}
	}
	for (const groupId of result.sources.keys()) {
		result.templates.set(
			groupId,
			doc.templates[groupId].map((line) => replacements.get(`${groupId}\u0000${line.slot}`) ?? line),
		);
	}
	const fitted = withCopiesInSong(lines, copiedInstances, input.songEnd);
	if (!fitted) return { ...result, blocked: true };
	return { ...result, lines: fitted, copiedGroupIds: [...copied] };
}

// -- Exports ------------------------------------------------------------------

export type { InstanceAnchors, TemplateCopy };
export { copyThroughTemplate, instanceAnchors };
