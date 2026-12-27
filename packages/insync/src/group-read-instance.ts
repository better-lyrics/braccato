import type { Instance, TemplateLine } from "./group";
import { sameSharedContent } from "./group-carried-line";
import { primeSlotLine, templateSlotLine } from "./group-flatten";
import { invertedIds, pairedIds, withLineIds } from "./group-line-ids";
import {
	type LineContent,
	fittedAnchor,
	lineContent,
	ownTimingOf,
	retimedLine,
	templateContent,
	untimedLine,
} from "./group-template-line";
import type { LyricLine, Syllable } from "./line";
import { isStructurallyEqual } from "./structural-equal";

// -- Types --------------------------------------------------------------------

type Timing = Pick<Syllable, "begin" | "end">;

interface HeldSlot {
	template: TemplateLine;
	line: LyricLine;
	content: LineContent;
}

interface TemplateSlot {
	template: TemplateLine;
	untimed?: LineContent;
}

// -- Helpers ------------------------------------------------------------------

// Times compare as whole milliseconds, a millisecond apart at most: what a save keeps and an export writes.
const withinOneMs = (a: number, b: number) => Math.abs(Math.round(a * 1000) - Math.round(b * 1000)) <= 1;

function sameToTheMs(a: unknown, b: unknown): boolean {
	return isStructurallyEqual(a, b, withinOneMs);
}

// The line under its template's ids, when the template holds the same content apart from timing.
function heldContent(line: LyricLine, slot: TemplateSlot) {
	const { template } = slot;
	if (line.detached || line.tracks.length !== template.tracks.length || !sameSharedContent(line, template)) return null;
	const renames = pairedIds(template, line);
	if (!renames) return null;
	const content = withLineIds(lineContent(line), template.id, invertedIds(renames));
	slot.untimed ??= untimedLine(templateContent(template));
	return isStructurallyEqual(untimedLine(content), slot.untimed) ? { content, renames } : null;
}

function sameTiming(actual: Timing, placed?: Timing): boolean {
	return sameToTheMs(actual.begin, placed?.begin) && sameToTheMs(actual.end, placed?.end);
}

// Held lines already match under the template ids apart from track and syllable times. The final round trip
// below still checks the entire line under its original ids.
function fitsAt({ template, content }: HeldSlot, at?: number): boolean {
	const placed = at === undefined ? undefined : retimedLine(template, at);
	if (placed && content.tracks.length !== placed.tracks.length) return false;
	return content.tracks.every((track, index) => {
		const other = placed?.tracks[index];
		// Untiming keeps only the main and background tracks. Compare any extra imported tracks in full.
		if (index > 1) return sameToTheMs(track, other);
		return (
			sameTiming(track, other) && track.syllables.every((syllable, i) => sameTiming(syllable, other?.syllables[i]))
		);
	});
}

// Untimed, placed at the first anchor that gives every held line back, or on its own timing.
function placement(
	held: readonly HeldSlot[],
	anchors: readonly (number | undefined)[],
): Pick<Instance, "at" | "ownTiming"> {
	if (held.every((slot) => fitsAt(slot))) return {};
	const at = anchors.find((anchor) => anchor !== undefined && held.every((slot) => fitsAt(slot, anchor)));
	if (at !== undefined) return { at };
	return { ownTiming: ownTimingOf(held.map(({ content }) => content)) };
}

// -- Functions ----------------------------------------------------------------

// One reader per group and document read. An edit can change a slot, a row or a nested syllable in place.
function instanceReader(template: readonly TemplateLine[]) {
	const bySlot = new Map<number, TemplateSlot>();
	for (const line of template) bySlot.set(line.slot, { template: line });
	return (groupId: string, idx: number, lines: readonly LyricLine[], anchor?: number): Instance => {
		const lineIds: Record<number, string> = {};
		const ids: Record<number, Record<string, string>> = {};
		const replaced: Record<number, LyricLine> = {};
		const held: HeldSlot[] = [];
		for (const line of lines) {
			const slot = line.templateLineIdx ?? 0;
			lineIds[slot] = line.id;
			const entry = bySlot.get(slot);
			const read = entry && heldContent(line, entry);
			if (!read || !entry) {
				replaced[slot] = line;
				continue;
			}
			if (Object.keys(read.renames).length) ids[slot] = read.renames;
			held.push({ template: entry.template, line, content: read.content });
		}
		const draft = { groupId, idx, ...placement(held, [anchor, fittedAnchor(held)]), lineIds };
		const withIds = { ...draft, ids };
		const unheld = new Set(
			held.filter(({ template, line }) => !sameToTheMs(templateSlotLine(template, withIds), line)),
		);
		for (const { template, line } of unheld) {
			replaced[template.slot] = line;
			delete ids[template.slot];
		}
		const instance = {
			...draft,
			...(Object.keys(ids).length && { ids }),
			...(Object.keys(replaced).length && { replaced }),
		};
		for (const slot of held) if (!unheld.has(slot)) primeSlotLine(slot.template, instance, slot.line);
		return instance;
	};
}

function readInstances(
	groupId: string,
	runs: readonly { idx: number; lines: readonly LyricLine[] }[],
	template: readonly TemplateLine[],
	anchors?: ReadonlyMap<number, number>,
): Instance[] {
	const read = instanceReader(template);
	return runs.map(({ idx, lines }) => read(groupId, idx, lines, anchors?.get(idx)));
}

// An instance read from flat lines against a template, at the given anchor when it fits to the millisecond.
function readInstance(
	groupId: string,
	idx: number,
	lines: readonly LyricLine[],
	template: readonly TemplateLine[],
	anchor?: number,
): Instance {
	return instanceReader(template)(groupId, idx, lines, anchor);
}

// -- Exports ------------------------------------------------------------------

export { readInstance, readInstances, sameToTheMs };
