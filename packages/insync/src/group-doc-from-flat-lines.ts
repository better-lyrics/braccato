import {
	type BodyItem,
	type Instance,
	type InstanceSpan,
	type LyricDoc,
	type TemplateLine,
	instanceSlots,
} from "./group";
import { withFlatLines } from "./group-flatten";
import { readInstances } from "./group-read-instance";
import { toTemplateLine } from "./group-template-line";
import { instanceBounds } from "./instance-bounds";
import { instanceKey } from "./instance-key";
import type { LyricLine } from "./line";
import { isWordSynced } from "./line-predicates";
import { isLineFullyTimed, isSyncableLine } from "./line-sync-progress";

// -- Types --------------------------------------------------------------------

// One instance's lines, wherever they sit, in song order.
interface InstanceRun {
	key: string;
	idx: number;
	lines: LyricLine[];
	slots: Set<number>;
}

interface GroupRead {
	template: readonly TemplateLine[];
	instances: Instance[];
}

type OpenSpan = InstanceSpan & { slots: number[] };

interface BodyRead {
	body: BodyItem[];
	runsByGroup: Map<string, InstanceRun[]>;
}

// -- Body ---------------------------------------------------------------------

// An instance is its group and index wherever its lines sit; the body keeps their order as spans. A line repeating a
// slot its instance already has stays a line of its own.
function readBody(lines: readonly LyricLine[]): BodyRead {
	const body: BodyItem[] = [];
	const runsByGroup = new Map<string, InstanceRun[]>();
	const runs = new Map<string, InstanceRun>();
	let open: OpenSpan | null = null;
	for (const line of lines) {
		const { groupId, instanceIdx, templateLineIdx: slot } = line;
		if (groupId === undefined || instanceIdx === undefined || slot === undefined) {
			body.push(line);
			open = null;
			continue;
		}
		const key = instanceKey(groupId, instanceIdx);
		let run = runs.get(key);
		if (run?.slots.has(slot)) {
			body.push(line);
			open = null;
			continue;
		}
		if (!run) {
			run = { key, idx: instanceIdx, lines: [], slots: new Set() };
			runs.set(key, run);
			const groupRuns = runsByGroup.get(groupId);
			if (groupRuns) groupRuns.push(run);
			else runsByGroup.set(groupId, [run]);
		}
		run.slots.add(slot);
		run.lines.push(line);
		if (open && open.key === key) open.slots.push(slot);
		else {
			const span: OpenSpan = { kind: "instance", key, slots: [slot] };
			body.push(span);
			open = span;
		}
	}
	return { body, runsByGroup };
}

// -- Templates ----------------------------------------------------------------

// The first fully timed instance, preferring word timing so none is dropped.
function templateRun(runs: readonly InstanceRun[], splitChar: string, preferredIdx?: number): InstanceRun {
	const preferred = runs.find((run) => run.idx === preferredIdx);
	if (preferred) return preferred;
	let first: InstanceRun | undefined;
	for (const run of runs) {
		const syncable = run.lines.filter((line) => !line.detached && isSyncableLine(line, splitChar));
		if (!syncable.length || !syncable.every((line) => isLineFullyTimed(line, splitChar))) continue;
		if (syncable.every(isWordSynced)) return run;
		first ??= run;
	}
	return first ?? runs[0];
}

function templateFromRuns(runs: readonly InstanceRun[], splitChar: string, preferredIdx?: number): TemplateLine[] {
	const bySlot = new Map<number, TemplateLine>();
	for (const run of [templateRun(runs, splitChar, preferredIdx), ...runs]) {
		if (run.lines.every((line) => bySlot.has(line.templateLineIdx ?? 0))) continue;
		const attached = run.lines.filter((line) => !line.detached);
		const at = instanceBounds(attached)?.begin;
		for (const line of attached) {
			const slot = line.templateLineIdx ?? 0;
			if (!bySlot.has(slot)) bySlot.set(slot, toTemplateLine(line, slot, at));
		}
	}
	return [...bySlot.values()].sort((a, b) => a.slot - b.slot);
}

// -- Groups -------------------------------------------------------------------

// What a doc already knows about a group: its template, the instance a copy came from, and each instance's anchor.
interface GroupHint {
	template?: readonly TemplateLine[];
	preferredIdx?: number;
	anchors?: ReadonlyMap<number, number>;
}

// A template is read again from the group's lines when an attached slot follows it in no instance, or it holds a slot
// no instance follows.
function isStale(template: readonly TemplateLine[], instances: readonly Instance[]): boolean {
	const followed = new Set<number>();
	const attached = new Set<number>();
	for (const instance of instances) {
		for (const slot of instanceSlots(instance)) {
			const replaced = instance.replaced?.[slot];
			if (!replaced) followed.add(slot);
			else if (!replaced.detached) attached.add(slot);
		}
	}
	const unfollowed = (slot: number) => !followed.has(slot);
	return [...attached].some(unfollowed) || template.some((line) => unfollowed(line.slot));
}

function readGroup(groupId: string, runs: readonly InstanceRun[], splitChar: string, hint: GroupHint = {}): GroupRead {
	const read = (template: readonly TemplateLine[]) => readInstances(groupId, runs, template, hint.anchors);
	if (hint.template) {
		const instances = read(hint.template);
		if (!isStale(hint.template, instances)) return { template: hint.template, instances };
	}
	const template = templateFromRuns(runs, splitChar, hint.preferredIdx);
	return { template, instances: read(template) };
}

// -- Functions ----------------------------------------------------------------

// Reads the given groups of a body; every other group keeps its instances and template from `previous`.
function readDoc(
	lines: LyricLine[],
	splitChar: string,
	hints: ReadonlyMap<string, GroupHint>,
	previous?: LyricDoc,
	changedGroups?: ReadonlySet<string>,
): LyricDoc {
	const { body, runsByGroup } = readBody(lines);
	const instances: Record<string, Instance> = {};
	const templates: Record<string, readonly TemplateLine[]> = {};
	for (const [groupId, runs] of runsByGroup) {
		const kept = !changedGroups?.has(groupId) && previous?.templates[groupId];
		if (kept && previous) {
			templates[groupId] = kept;
			for (const { key } of runs) instances[key] = previous.instances[key];
			continue;
		}
		const read = readGroup(groupId, runs, splitChar, hints.get(groupId));
		templates[groupId] = read.template;
		runs.forEach((run, order) => {
			instances[run.key] = read.instances[order];
		});
	}
	return withFlatLines({ body, instances, templates }, lines);
}

// The one reader of flat lines into a doc: loads, imports and lines written without their doc. The doc flattens back
// to these lines, to the millisecond, and is kept with these very lines.
function docFromFlatLines(
	lines: LyricLine[],
	splitChar: string,
	hints: ReadonlyMap<string, GroupHint> = new Map(),
): LyricDoc {
	return readDoc(lines, splitChar, hints);
}

// The doc of new lines that keeps the instances and templates of every group whose lines did not change.
function docAfterLines(
	previous: LyricDoc,
	lines: LyricLine[],
	changedGroups: ReadonlySet<string>,
	hints: ReadonlyMap<string, GroupHint>,
	splitChar: string,
): LyricDoc {
	return readDoc(lines, splitChar, hints, previous, changedGroups);
}

// -- Exports ------------------------------------------------------------------

export type { GroupHint };
export { docAfterLines, docFromFlatLines };
