import { detectFormat } from "@braccato/parsers/format";
import { changedRange, editedLine, sameRanges, splitLines } from "./lines.js";
import {
	EVERYTHING,
	NOTHING,
	type StyleWindow,
	firstChange,
	firstIndex,
	projectLine,
	shiftWindow,
	visibleWindow,
} from "./styleWindow.js";
import { type PaintedLine, tokenPainter } from "./tokenHighlights.js";
import { type XmlCheckpoint, tokenizeLines, tokenizeXml } from "./tokenize.js";
import type { LyricFormat, Token } from "./types.js";

export const SYNCED_BOX_PROPERTIES = [
	"font-family",
	"font-size",
	"font-weight",
	"font-style",
	"font-stretch",
	"font-variant",
	"font-feature-settings",
	"font-kerning",
	"line-height",
	"letter-spacing",
	"word-spacing",
	"tab-size",
	"direction",
	"text-align",
	"text-indent",
	"text-transform",
	"word-break",
	"overflow-wrap",
	"box-sizing",
	"padding-top",
	"padding-right",
	"padding-bottom",
	"padding-left",
	"border-top-width",
	"border-right-width",
	"border-bottom-width",
	"border-left-width",
] as const;

export function layerText(src: string): string {
	return src.endsWith("\n") ? `${src} ` : src;
}

export interface EditorOptions {
	/**
	 * Fixed format; omitted means detect on every render so pasting a different format re-colours.
	 * Read once at attach time: later writes to this object are ignored. Change it with `EditorHandle.setFormat`.
	 */
	format?: LyricFormat;
}

export interface EditorHandle {
	wrap: HTMLElement;
	layer: HTMLElement;
	/** Re-renders from `textarea.value`. Call it after every programmatic write, which fires no `input` event. */
	refresh(): void;
	/**
	 * Changes the fixed format of the live editor without re-attaching, so the textarea keeps its native undo
	 * history. `undefined` goes back to detecting the format on every render. Re-renders at once; does nothing
	 * when the format is unchanged or the editor is destroyed. It does not replace `refresh()` after a
	 * programmatic write to `textarea.value`.
	 */
	setFormat(format?: LyricFormat): void;
	destroy(): void;
}

/** Layer heights styled above and below the visible box. Scrolling past a quarter of that restyles once scrolling settles; past all of it, at once. */
const WINDOW_MARGIN = 1;
const WINDOW_SLACK = 0.25;
const SETTLE_MS = 150;
/** Edits that change the length by more than this share of the styled range in total can pull unstyled text into view. */
const REMEASURE_SHARE = 0.125;

const attached = new WeakMap<HTMLTextAreaElement, EditorHandle>();

/**
 * Lays a highlighted layer under `textarea`. The editor copies `options` at attach time and owns its format from
 * then on. Attaching a textarea that already has a live editor returns that handle and ignores the new
 * `options`; call `setFormat` on the handle to change the format.
 */
export function attachEditor(textarea: HTMLTextAreaElement, options: EditorOptions = {}): EditorHandle {
	const existing = attached.get(textarea);
	if (existing) return existing;
	let format = options.format;
	const doc = textarea.ownerDocument;
	const view = doc.defaultView;
	if (!view) throw new Error("attachEditor needs a textarea in a document with a window");
	if (!textarea.parentNode)
		throw new Error("attachEditor needs a textarea that is already in the DOM (it has no parent)");
	const wrap = doc.createElement("div");
	wrap.className = "bh-edit";
	const layer = doc.createElement("pre");
	layer.className = "bh bh-layer";
	layer.setAttribute("aria-hidden", "true");
	textarea.before(wrap);
	wrap.append(layer, textarea);
	const addedInputClass = !textarea.classList.contains("bh-input");
	textarea.classList.add("bh-input");

	const boxValues = new Map<string, string>();
	const typedStyle = typeof textarea.computedStyleMap === "function" ? textarea.computedStyleMap() : null;
	const syncBox = (): boolean => {
		const computed = view.getComputedStyle(textarea);
		let changed = false;
		for (const prop of SYNCED_BOX_PROPERTIES) {
			// Blink floors a unitless line-height to 1/64px but rounds a px one, so copying the px drifts every row.
			const value = (prop === "line-height" && typedStyle?.get(prop)?.toString()) || computed.getPropertyValue(prop);
			if (boxValues.get(prop) === value) continue;
			boxValues.set(prop, value);
			layer.style.setProperty(prop, value);
			changed = true;
		}
		const dir = textarea.getAttribute("dir");
		if (dir === layer.getAttribute("dir")) return changed;
		if (dir === null) layer.removeAttribute("dir");
		else layer.setAttribute("dir", dir);
		return true;
	};
	const boxPx = (prop: string) => Number.parseFloat(boxValues.get(prop) ?? "") || 0;
	const insets = new Map<string, number>();
	const setInset = (side: "left" | "right" | "bottom", value: number) => {
		if ((insets.get(side) ?? 0) === value) return;
		insets.set(side, value);
		layer.style.setProperty(side, `${value}px`);
	};
	// A classic scrollbar comes out of the textarea's content box; the layer has none, so it gives up the same strip.
	const syncGutters = (entry: ResizeObserverEntry | undefined) => {
		const border = entry?.borderBoxSize?.[0];
		const content = entry?.contentBoxSize?.[0];
		if (!border || !content) return;
		if (view.getComputedStyle(textarea).getPropertyValue("writing-mode") !== "horizontal-tb") {
			for (const side of ["left", "right", "bottom"] as const) setInset(side, 0);
			return;
		}
		const frame = (a: string, b: string) =>
			boxPx(`padding-${a}`) + boxPx(`padding-${b}`) + boxPx(`border-${a}-width`) + boxPx(`border-${b}-width`);
		const snap = (px: number) => Math.max(0, Math.round(px * 64) / 64);
		const inline = snap(border.inlineSize - content.inlineSize - frame("left", "right"));
		const block = snap(border.blockSize - content.blockSize - frame("top", "bottom"));
		// clientLeft is a rounded integer while borders can be fractional, so a sub-pixel remainder is rounding, not gutter.
		const leftRaw = inline > 0 ? snap(Math.min(inline, textarea.clientLeft - boxPx("border-left-width"))) : 0;
		const left = leftRaw < 1 ? 0 : inline - leftRaw < 1 ? inline : leftRaw;
		setInset("left", left);
		setInset("right", inline - left);
		setInset("bottom", block);
	};
	let scrolledTo = 0;
	const syncScroll = () => {
		scrolledTo = textarea.scrollTop;
		layer.scrollTop = scrolledTo;
		layer.scrollLeft = textarea.scrollLeft;
	};
	let editedSinceMeasure = 0;
	let lines: string[] = [];
	const checkpoints: XmlCheckpoint[] = [];
	let starts: number[] = [];
	type Row = { element: HTMLElement; node: Text; shown: readonly Token[]; painted: PaintedLine };
	const noTokens: readonly Token[] = [];
	let rows: Row[] = [];
	let source = "";
	let sourceFormat: LyricFormat = "plain";
	let styled = EVERYTHING;
	const painter = tokenPainter(view);

	// A large insertion can expand the old window to cover the whole paste. Wait for
	// the scheduled measurement before creating ranges for the changed lines.
	const needsMeasure = () => editedSinceMeasure > (styled.to - styled.from) * REMEASURE_SHARE;
	const replaceLines = (start: number, prevEnd: number, nextEnd: number) => {
		for (let k = start; k < prevEnd; k++) {
			painter?.clear(rows[k].painted);
			rows[k].element.remove();
		}
		const fragment = doc.createDocumentFragment();
		const added: Row[] = [];
		for (let k = start; k < nextEnd; k++) {
			const element = doc.createElement("span");
			element.className = "bh-line";
			const node = doc.createTextNode(lines[k]);
			element.appendChild(node);
			fragment.appendChild(element);
			added.push({ element, node, shown: noTokens, painted: undefined });
		}
		layer.insertBefore(fragment, rows[prevEnd]?.element ?? null);
		rows = rows.length ? rows.slice(0, start).concat(added, rows.slice(prevEnd)) : added;
	};
	const clearPaint = () => {
		for (const row of rows) painter?.clear(row.painted);
		rows = [];
	};
	// Blink reuses wrapped text after a small replacement on a long line. Gecko is
	// faster with a whole-node write on shorter TTML and word-timed lines.
	const gecko = view.CSS?.supports?.("-moz-appearance", "none");
	const patchLine = (index: number, offset?: number) => {
		const text = lines[index];
		const { node } = rows[index];
		const prev = node.data;
		if (offset !== undefined && !gecko && prev.length > 4096 && prev !== text) {
			const limit = Math.min(text.length, prev.length) - offset;
			let tail = 0;
			while (tail < limit && prev.charCodeAt(prev.length - tail - 1) === text.charCodeAt(text.length - tail - 1))
				tail++;
			node.replaceData(offset, prev.length - offset - tail, text.slice(offset, text.length - tail));
		} else if (prev !== text) node.data = text;
		if (needsMeasure()) restyleLine(index);
	};
	const restyleLine = (index: number, tokens: readonly Token[] = noTokens) => {
		const row = rows[index];
		const prev = row.shown;
		row.shown = tokens;
		if (!painter || sameRanges(prev, tokens)) return;
		painter.clear(row.painted);
		row.painted = painter.paint(row.node, tokens);
	};
	const lineAt = (offset: number) => Math.max(0, firstIndex(starts.length, (k) => starts[k] > offset) - 1);
	const linesIn = ({ from, to }: StyleWindow) => [lineAt(from), lineAt(Math.max(from, to - 1))];
	const paint = (onlyLine?: number) => {
		if (!painter || !rows.length || styled.to <= styled.from || needsMeasure()) return;
		const { from, to } = styled;
		const [first, last] = linesIn(styled);
		if (sourceFormat !== "ttml") {
			if (onlyLine !== undefined && (onlyLine < first || onlyLine > last)) return;
			for (let k = onlyLine ?? first; k <= (onlyLine ?? last); k++) {
				const tokens = tokenizeLines(lines[k], sourceFormat, starts[k], styled);
				restyleLine(k, projectLine(tokens, starts[k], styled, lines[k]));
			}
			return;
		}
		// A checkpoint before "<" or "</" can split punctuation. Resume two characters
		// before the window and pad the first line to preserve text-node offsets.
		const point = checkpoints[firstIndex(checkpoints.length, (k) => checkpoints[k].at + 2 > from) - 1];
		const at = point?.at ?? 0;
		const start = lineAt(at);
		const tokens = tokenizeXml(source, point, to, checkpoints);
		if (at > starts[start]) tokens.unshift({ type: "text", text: source.slice(starts[start], at) });
		const fresh = lines.length === 1 ? [tokens] : splitLines(tokens);
		for (let k = first; k <= last; k++) restyleLine(k, projectLine(fresh[k - start], starts[k], styled, lines[k]));
	};
	const render = (full: boolean) => {
		if (full) boxValues.clear();
		const boxChanged = syncBox();
		const src = textarea.value;
		const text = layerText(src);
		const nextFormat = painter ? (format ?? detectFormat(src)) : "plain";
		if (!full && !boxChanged && text === source && nextFormat === sourceFormat) return;
		const prevLines = lines;
		const delta = text.length - source.length;
		const edit = full ? 0 : firstChange(source, text);
		const index = lineAt(edit);
		const end = starts[index + 1] ?? source.length;
		const nextEnd = end + delta;
		while (checkpoints.length && checkpoints.at(-1)!.at >= edit) checkpoints.pop();
		const local =
			!full &&
			lines.length &&
			nextFormat === sourceFormat &&
			nextEnd > starts[index] &&
			typeof structuredClone === "function" &&
			text.indexOf("\n", starts[index]) === (index + 1 < lines.length ? nextEnd - 1 : -1) &&
			text.endsWith(source.slice(end));
		const patch =
			local && nextFormat === "ttml"
				? editedLine(source, text, rows[index].shown, starts[index], edit, styled)
				: undefined;
		if (!full) styled = shiftWindow(styled, source, text, edit);
		editedSinceMeasure += Math.abs(delta);
		source = text;
		sourceFormat = nextFormat;
		if (local) {
			// A slice would keep a previous textarea value alive for every edited line.
			lines[index] = lines.length === 1 ? text : structuredClone(text.slice(starts[index], nextEnd));
			if (delta) for (let i = index + 1; i < starts.length; i++) starts[i] += delta;
			patchLine(index, edit - starts[index]);
			if (patch && !needsMeasure()) restyleLine(index, patch);
			else paint(index);
		} else {
			lines = text.match(/[^\n]*\n|[^\n]+/g) ?? [];
			starts = lines.length ? [0] : [];
			for (let i = 1; i < lines.length; i++) starts.push(starts[i - 1] + lines[i - 1].length);
			if (full) {
				clearPaint();
				layer.replaceChildren();
				replaceLines(0, 0, lines.length);
			} else {
				const { start, prevEnd, nextEnd } = changedRange(prevLines, lines);
				if (prevEnd === nextEnd) for (let k = start; k < prevEnd; k++) patchLine(k);
				else replaceLines(start, prevEnd, nextEnd);
			}
			paint();
		}
		painter?.flush();
		if (full) syncScroll();
		if (full || boxChanged || !Number.isFinite(styled.to) || lines.length !== prevLines.length || needsMeasure())
			scheduleRestyle();
	};
	let measuredAt = Number.NaN;
	let settle = 0;
	// Restyling relays out the rest of a long line, so while the visible text is still styled it waits for scrolling to stop.
	const restyle = (urgentOnly: boolean) => {
		const height = layer.clientHeight;
		if (!height) return;
		const drift = Number.isNaN(measuredAt) ? Number.POSITIVE_INFINITY : Math.abs(scrolledTo - measuredAt);
		if (drift <= height * WINDOW_SLACK) return;
		if (urgentOnly && drift < height * WINDOW_MARGIN) {
			view.clearTimeout(settle);
			settle = view.setTimeout(() => restyle(false), SETTLE_MS);
			return;
		}
		const prev = styled;
		const deferred = needsMeasure();
		styled = visibleWindow({ layer, rows, starts, length: source.length }, WINDOW_MARGIN);
		measuredAt = Number.isFinite(styled.to) ? scrolledTo : Number.NaN;
		editedSinceMeasure = 0;
		if (!lines.length || (!deferred && prev.from === styled.from && prev.to === styled.to)) return;
		const [prevFirst, prevLast] = linesIn(prev);
		const [first, last] = linesIn(styled);
		for (let k = prevFirst; k <= prevLast; k++) if (k < first || k > last) restyleLine(k);
		paint();
		painter?.flush();
	};
	let frame = 0;
	const scheduleRestyle = () => {
		measuredAt = Number.NaN;
		if (!frame)
			frame = view.requestAnimationFrame(() => {
				frame = 0;
				restyle(true);
			});
	};
	let destroyed = false;
	const refresh = () => {
		if (!destroyed) render(true);
	};
	const update = () => render(false);
	const onScroll = () => {
		syncScroll();
		restyle(true);
	};
	const onResize = (entries: ResizeObserverEntry[]) => {
		syncBox();
		syncGutters(entries[entries.length - 1]);
		measuredAt = Number.NaN;
		restyle(false);
	};

	const resize = new view.ResizeObserver(onResize);
	resize.observe(textarea);
	textarea.addEventListener("input", update);
	textarea.addEventListener("scroll", onScroll, { passive: true });
	doc.fonts?.addEventListener("loadingdone", scheduleRestyle);
	if (layer.clientHeight || layer.offsetParent === null) styled = NOTHING;
	refresh();

	const handle: EditorHandle = {
		wrap,
		layer,
		refresh,
		setFormat(next) {
			if (destroyed || next === format) return;
			format = next;
			render(false);
		},
		destroy() {
			if (destroyed) return;
			destroyed = true;
			attached.delete(textarea);
			resize.disconnect();
			view.cancelAnimationFrame(frame);
			view.clearTimeout(settle);
			clearPaint();
			painter?.flush();
			textarea.removeEventListener("input", update);
			textarea.removeEventListener("scroll", onScroll);
			doc.fonts?.removeEventListener("loadingdone", scheduleRestyle);
			if (addedInputClass) textarea.classList.remove("bh-input");
			wrap.before(textarea);
			wrap.remove();
		},
	};
	attached.set(textarea, handle);
	return handle;
}
