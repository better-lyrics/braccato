// `createLyricsRenderer` over the Rust renderer, with the shape `@braccato/core` gives it, so a
// consumer written against core can switch renderers without changing how it drives one.
//
// What differs underneath: the renderer draws on its own animation frames, so `tick` only hands it
// the player snapshot (time, play state and when it was read) and frames in between carry the time
// forward; the lines it hands out (`lines`) are records over the Rust song, whose `time` writes go
// back to it; and decorations are hung on a line by this module's `injectTranslation` and
// `injectRomanization` rather than written into its element.

import type { LineClickDetail, ScrollStateDetail, StageLayoutDetail } from "../js/element.js";
import type {
	AnimationTickStatus,
	FontOptions,
	LineData,
	Lyric,
	LyricPart,
	LyricSyncType,
	LyricsRenderer,
	LyricsRendererOptions,
	PartData,
	SetLyricsOptions,
	TickOptions,
	WasmSource,
} from "../js/renderer.js";
import init, { initSync, Renderer, acquireBackground } from "../pkg/braccato_core_rs.js";
import { joinPresentation } from "./commands.js";
import { configureFallback, recoverGpu } from "./fallback.js";
import { type AutomaticFonts, configureFonts, newView } from "./fonts.js";

export { decodeWebFont } from "../pkg/braccato_core_rs.js";

// -- Loading --------------------------------------------

let ready: Promise<void> | null = null;
let loaded = false;

/**
 * Loads the wasm. `source` is anything wasm-bindgen's loader takes: a URL (by default the file next
 * to this module), a `Response`, bytes or a compiled `WebAssembly.Module`. Resolves once renderers can
 * be created; later calls return the same promise.
 */
export function load(source?: WasmSource, fonts?: FontOptions, webglModule?: string) {
	configureFallback(webglModule);
	ready ??= init(source === undefined ? undefined : { module_or_path: source }).then(() => {
		loaded = true;
	});
	return fonts ? ready.then(() => configureFonts(fonts)) : ready;
}

/** Loads the wasm from bytes or a compiled module without waiting. */
export function loadSync(module: BufferSource | WebAssembly.Module, fonts?: FontOptions, webglModule?: string) {
	configureFallback(webglModule);
	if (!loaded) {
		initSync({ module });
		loaded = true;
		ready ??= Promise.resolve();
	}
	if (fonts) configureFonts(fonts);
}

/** Whether `createLyricsRenderer` can be called. */
export function isLoaded() {
	return loaded;
}

// The optional background module uses the same initialized Wasm instance.
load.acquireBackground = Object.assign((canvas: HTMLCanvasElement) => acquireBackground(canvas), { joinPresentation });

// -- Module-wide state --------------------------------------------

/** Every renderer not yet destroyed. */
const live = new Set<View>();

interface View {
	indexOf(element: Element): number;
	timing(element: HTMLElement, part?: number): Float64Array | [number, number];
	setStart(element: HTMLElement, part: number | undefined, value: number): void;
	hangTranslation(index: number, text: string | null, language?: string): boolean;
	hangRomanization(index: number, text: string | null, timed?: LyricPart[] | null): boolean;
	resetClock(): void;
	canvas(): HTMLCanvasElement | null;
	ownsCanvas(canvas: HTMLCanvasElement): boolean;
	container(): HTMLElement | null;
	snapshot(): HTMLCanvasElement | null;
	resumeAutoscroll(): void;
}

// Replayed in insertion order when the GPU backend changes.
type Edit =
	| ["setStart", number, number | undefined, number]
	| ["hangTranslation", number, string | undefined, string | undefined]
	| ["hangRomanization", number, string | undefined, LyricPart[] | null];

/** The last player snapshot any renderer here was ticked with, as core keeps it. */
const NO_SNAPSHOT = -1;
const snapshot = { timeS: 0, isPlaying: false, eventCreationTime: NO_SNAPSHOT };

/** Forgets the last player snapshot, as a new song should. */
export function resetPlaybackClock() {
	snapshot.timeS = 0;
	snapshot.isPlaying = false;
	snapshot.eventCreationTime = NO_SNAPSHOT;
	for (const view of live) view.resetClock();
}

/** Resumes autoscroll in every view a reader scrolled away in. */
export function resumeAllAutoscroll() {
	for (const view of live) view.resumeAutoscroll();
}

function owner(lyricElement: Element) {
	for (const view of live) {
		const index = view.indexOf(lyricElement);
		if (index >= 0) return { view, index };
	}
	return null;
}

/**
 * A 2D copy of what the renderer drawing on `canvas` shows now, styled like it, or null when no
 * renderer here draws on it. For a host that clones the page to animate it away: a WebGPU canvas
 * clones blank.
 */
export function snapshotCanvas(canvas: HTMLCanvasElement) {
	for (const view of live) {
		if (view.ownsCanvas(canvas)) return view.snapshot();
	}
	return null;
}

/** The canvas the renderer that built `container` draws on, or null. */
export function canvasFor(container: HTMLElement) {
	for (const view of live) {
		if (view.container() === container) return view.canvas();
	}
	return null;
}

/** Whether `lyricElement` is a line one of this module's renderers built. */
export function ownsLine(lyricElement: Element) {
	return owner(lyricElement) !== null;
}

// -- Decorations --------------------------------------------

function normalizeLanguage(language?: string | null) {
	if (!language || language === "auto" || language === "und") return "";
	try {
		return Intl.getCanonicalLocales(language.trim().replaceAll("_", "-"))[0] ?? "";
	} catch {
		return "";
	}
}

/** Hangs a translation on a line. A translation that only repeats the line is not shown. */
export function injectTranslation(_doc: Document, lyricElement: HTMLElement, text: string, language?: string | null) {
	const match = owner(lyricElement);
	if (match) match.view.hangTranslation(match.index, text, normalizeLanguage(language));
}

/** Hangs a romanization on a line, swept by `timedRomanization` when it has timed parts. */
export function injectRomanization(
	_doc: Document,
	lyricElement: HTMLElement,
	_lineData: unknown,
	text: string,
	timedRomanization: LyricPart[] | null = null,
) {
	const match = owner(lyricElement);
	if (match) match.view.hangRomanization(match.index, text, timedRomanization);
}

/** Takes a line's translation off. Answers whether it had one. */
export function removeTranslation(lyricElement: HTMLElement) {
	const match = owner(lyricElement);
	return match ? match.view.hangTranslation(match.index, null) : false;
}

/** Takes a line's romanization off. Answers whether it had one. */
export function removeRomanization(lyricElement: HTMLElement, _lineData?: unknown) {
	const match = owner(lyricElement);
	return match ? match.view.hangRomanization(match.index, null) : false;
}

// -- Line records --------------------------------------------

// Core's `LineData` and `PartData` are its live render state. Here they are views of the Rust song:
// `time` and `duration` read it, and writing `time` moves the line or part. The other fields exist
// so code that sets them keeps working, and mean nothing to this renderer.

class PartRecord implements PartData {
	#view: View;
	#line: LineRecord;
	#index: number;
	#handle: HTMLSpanElement | undefined;
	text: string;
	animations: Animation[] = [];

	constructor(view: View, line: LineRecord, index: number, text: string) {
		this.#view = view;
		this.#line = line;
		this.#index = index;
		this.text = text;
	}

	// Only the compatibility API can request a word element. It stays detached.
	get lyricElement() {
		if (!this.#handle) {
			this.#handle = this.#line.lyricElement.ownerDocument.createElement("span");
			this.#handle.className = "blyrics--word";
			this.#handle.textContent = this.text;
		}
		return this.#handle;
	}

	get time() {
		return this.#view.timing(this.#line.lyricElement, this.#index)[0];
	}
	set time(value: number) {
		this.#view.setStart(this.#line.lyricElement, this.#index, value);
	}
	get duration() {
		return this.#view.timing(this.#line.lyricElement, this.#index)[1];
	}
}

class LineRecord implements LineData {
	#view: View;
	lyricElement: HTMLElement;
	parts: PartRecord[] = [];
	isScrolled = false;
	isAnimationPlayStatePlaying = false;
	accumulatedOffsetMs = 0;
	isAnimating = false;
	lastAnimSetupAt = 0;
	isSelected = false;
	height = -1;
	position = -1;
	decorations = new Map<HTMLElement, number>();
	animations: Animation[] = [];

	constructor(view: View, element: HTMLElement) {
		this.#view = view;
		this.lyricElement = element;
	}

	setParts(words: string[]) {
		for (let i = 0; i < words.length; i++) {
			if (this.parts[i]?.text !== words[i]) this.parts[i] = new PartRecord(this.#view, this, i, words[i]);
		}
		this.parts.length = words.length;
	}

	get time() {
		return this.#view.timing(this.lyricElement)[0];
	}
	set time(value: number) {
		this.#view.setStart(this.lyricElement, undefined, value);
	}
	get duration() {
		return this.#view.timing(this.lyricElement)[1];
	}
}

// -- The renderer --------------------------------------------

const SEEK_EVENT = "braccato:seek";
const SCROLLABLE_OVERFLOW = new Set(["auto", "scroll"]);

function noop() {}

function findScrollElement(win: Window, mount: HTMLElement | null) {
	for (let element = mount; element; element = element.parentElement) {
		if (SCROLLABLE_OVERFLOW.has(win.getComputedStyle(element).overflowY)) return element;
	}
	return mount?.ownerDocument.scrollingElement ?? null;
}

function resolveTickOptions(options: Partial<TickOptions>) {
	return {
		eventCreationTime: options.eventCreationTime ?? NO_SNAPSHOT,
		isPlaying: Boolean(options.isPlaying),
		smoothScroll: options.smoothScroll ?? true,
		globalLyricOffset: options.globalLyricOffset ?? 0,
		lyricOffset: options.lyricOffset ?? 0,
		richsyncOffsetTrim: options.richsyncOffsetTrim ?? 0,
		lineOffsetTrim: options.lineOffsetTrim ?? 0,
		passiveScrollEnabled: options.passiveScrollEnabled ?? false,
		playbackRate: options.playbackRate ?? 1,
	};
}

/**
 * A lyrics view with `@braccato/core`'s `LyricsRenderer` interface, drawn by the Rust renderer.
 * `load()` must have resolved first.
 */
export function createLyricsRenderer(rendererOptions: LyricsRendererOptions): LyricsRenderer {
	if (!loaded) throw new Error("@braccato/core: call load() before createLyricsRenderer()");
	const doc = rendererOptions.document;
	const win = rendererOptions.window as Window & typeof globalThis;
	const layout = rendererOptions.layout ?? "scroll";
	const given = rendererOptions.host ?? {};
	let mount = rendererOptions.mount ?? null;
	let rust: Renderer | null = null;
	let Backend = Renderer;
	let song: { lyrics: Lyric[]; options: SetLyricsOptions } | null;
	let tickOptions: ReturnType<typeof resolveTickOptions> | undefined;
	const edits = new Map<string, Edit>();
	const recover = recoverGpu((Fallback) => {
		if (destroyed) return;
		cancelPreparation();
		Backend = Fallback;
		automatic?.stop();
		rust!.destroy();
		rust!.free();
		// ensure() below can assign a new renderer through the closure.
		rust = null as Renderer | null;
		recordsGeneration = -1;
		if (!attached || !song) return;
		ensure(mount!);
		applySong();
		for (const [method, ...args] of edits.values()) {
			// The tuple pairs each method with its arguments before destructuring.
			(rust![method] as (...values: typeof args) => void)(...args);
		}
		if (tickOptions) rust!.setTickOptions(tickOptions);
		if (sent) rust!.setSnapshot(sent.timeS, sent.isPlaying, sent.eventCreationTime);
		rust!.setHidden(!host.isViewVisible());
	});
	let automatic: AutomaticFonts | undefined;

	let attached = false;
	let destroyed = false;
	let listening: HTMLElement | null = null;
	let scrollElement: Element | null | undefined;
	let tickKey = "";
	let records: LineRecord[] = [];
	let recordsGeneration = -1;
	let pendingPosition: { isTicking: () => boolean; retick: () => void; frame: number } | null = null;
	let lastCss: string | null = null;
	let program: Parameters<LyricsRenderer["setTheme"]>[1];
	function applyTheme() {
		if (!rust || lastCss === null) return;
		if (program) rust.setProgram(lastCss, program);
		else rust.setTheme(lastCss);
	}

	let walkedMount: HTMLElement | null | undefined;
	let walkedScrollElement: Element | null = null;
	const host = {
		isViewVisible: given.isViewVisible ?? (() => true),
		isLoaderActive: given.isLoaderActive ?? (() => false),
		syncAdState: given.syncAdState ?? (() => false),
		getScrollElement:
			given.getScrollElement ??
			(() => {
				if (mount !== walkedMount) {
					walkedMount = mount;
					walkedScrollElement = findScrollElement(win, mount);
				}
				return walkedScrollElement;
			}),
		setResumeAffordanceVisible: given.setResumeAffordanceVisible ?? noop,
		seek:
			given.seek ??
			((timeS: number) => mount?.dispatchEvent(new win.CustomEvent(SEEK_EVENT, { detail: timeS, bubbles: true }))),
		log: given.log ?? noop,
		onStageLayout: given.onStageLayout,
	};

	const onEvent = (event: Event) => {
		const detail = (event as CustomEvent<LineClickDetail | ScrollStateDetail | StageLayoutDetail>).detail ?? {};
		switch (event.type) {
			case "braccato:line-click":
				host.seek((detail as LineClickDetail).timeS);
				break;
			case "braccato:scroll-state":
				host.setResumeAffordanceVisible(Boolean((detail as ScrollStateDetail).userScrolling));
				break;
			case "braccato:stage-layout":
				host.onStageLayout?.((detail as StageLayoutDetail).box ?? null);
				break;
		}
	};
	const EVENTS = ["braccato:line-click", "braccato:scroll-state", "braccato:stage-layout"];

	function listenOn(element: HTMLElement) {
		if (listening === element) return;
		listening?.removeEventListener("braccato:error", recover, true);
		for (const name of EVENTS) listening?.removeEventListener(name, onEvent);
		listening = element;
		element.addEventListener("braccato:error", recover, true);
		for (const name of EVENTS) element.addEventListener(name, onEvent);
	}

	function syncScrollElement() {
		const element = host.getScrollElement() ?? null;
		if (element !== scrollElement) {
			scrollElement = element;
			rust!.setScrollElement(element);
		}
	}

	function ensure(nextMount: HTMLElement) {
		if (rust && nextMount.ownerDocument !== doc) {
			throw new Error("@braccato/core: a renderer stays in the document it was created for");
		}
		if (!rust) {
			const created = newView(Backend, nextMount, rendererOptions.fonts);
			const next = created.renderer;
			automatic = created.automatic;
			if (rendererOptions.fonts?.length) {
				try {
					next.setFonts(rendererOptions.fonts);
				} catch (error) {
					next.destroy();
					next.free();
					throw error;
				}
			}
			rust = next;
			rust.setLayout(layout);
			rust.setDecorations(false, false);
			// Core leaves telling a reader's scroll apart to the host, through noteUserScroll.
			rust.setScrollDetection(false);
			applyTheme();
			automatic?.theme(lastCss ?? "");
			scrollElement = undefined;
		} else if (nextMount !== mount || !attached) {
			rust.setHost(nextMount);
		}
		mount = nextMount;
		attached = true;
		listenOn(nextMount);
		syncScrollElement();
	}

	function syncRecords() {
		if (!rust || !attached) {
			records = [];
			recordsGeneration = -1;
			return records;
		}
		const generation = rust.generation;
		if (generation === recordsGeneration) return records;
		recordsGeneration = generation;
		const byElement = new Map(records.map((record) => [record.lyricElement, record]));
		records = rust.lineElements().map(({ element, parts }: { element: HTMLElement; parts: string[] }) => {
			const record = byElement.get(element) ?? new LineRecord(view, element);
			record.setParts(parts);
			return record;
		});
		Object.freeze(records);
		return records;
	}

	function indexOf(lyricElement: Element) {
		return rust && attached ? rust.lineIndex(lyricElement) : -1;
	}

	/** The snapshot last handed to Rust. */
	let sent: typeof snapshot | null = null;

	// What the records and the module-level helpers reach this renderer through.
	const view: View = {
		indexOf,
		timing(lyricElement, part) {
			const index = indexOf(lyricElement);
			return (index >= 0 && rust!.timing(index, part)) || [0, 0];
		},
		setStart(lyricElement, part, value) {
			const index = indexOf(lyricElement);
			if (index >= 0 && Number.isFinite(value)) {
				rust!.setStart(index, part, value);
				edits.set(`time:${index}:${part}`, ["setStart", index, part, value]);
			}
		},
		hangTranslation(index, text, language) {
			automatic?.decoration(text);
			edits.set(`hangTranslation:${index}`, ["hangTranslation", index, text ?? undefined, language ?? undefined]);
			return rust!.hangTranslation(index, text ?? undefined, language ?? undefined);
		},
		hangRomanization(index, text, timed) {
			automatic?.decoration(text);
			edits.set(`hangRomanization:${index}`, ["hangRomanization", index, text ?? undefined, timed ?? null]);
			return rust!.hangRomanization(index, text ?? undefined, timed ?? null);
		},
		resetClock() {
			sent = null;
			rust?.resetClock();
		},
		canvas() {
			return rust?.canvas ?? null;
		},
		ownsCanvas(canvas) {
			return rust?.ownsCanvas(canvas) ?? false;
		},
		container() {
			return rust && attached ? rust.container : null;
		},
		snapshot() {
			return rust?.snapshot() ?? null;
		},
		resumeAutoscroll() {
			rust?.resumeAutoscroll();
		},
	};
	live.add(view);

	function tick(currentTimeS: number, options: TickOptions): AnimationTickStatus {
		if (destroyed) return "lyrics-missing";
		const resolved = resolveTickOptions(options ?? {});
		snapshot.timeS = currentTimeS;
		snapshot.isPlaying = resolved.isPlaying;
		snapshot.eventCreationTime = resolved.eventCreationTime;
		if (currentTimeS === 0 && !resolved.isPlaying) {
			// As in core, a stop at zero (a player loading, or between songs) moves nothing. Core
			// simply skips the tick; this renderer runs its own clock from the last snapshot, so it is
			// told to hold where that clock had got to.
			if (sent?.isPlaying) {
				const now = Date.now();
				const elapsedS = sent.eventCreationTime > 0 ? Math.max(0, now - sent.eventCreationTime) / 1000 : 0;
				sent = {
					timeS: sent.timeS + elapsedS * (resolved.playbackRate ?? 1),
					isPlaying: false,
					eventCreationTime: now,
				};
				rust?.setSnapshot(sent.timeS, false, now);
			}
			return "ok";
		}
		if (!host.isViewVisible() || host.syncAdState()) {
			rust?.setHidden(true);
			return "ok";
		}
		if (!rust || !attached || !rust.hasSong()) {
			host.log("No lyrics have been built for this view to render");
			return "lyrics-missing";
		}
		rust.setHidden(false);
		syncScrollElement();
		// As core: unsynced lyrics hold their drift while the host shows its loader (a better source
		// still on its way). The host slides the lyrics down under it, and a drift would carry the
		// loader out of view and the canvas's top edge into it.
		resolved.passiveScrollEnabled &&= !host.isLoaderActive();
		const key = JSON.stringify([
			resolved.smoothScroll,
			resolved.globalLyricOffset,
			resolved.lyricOffset,
			resolved.richsyncOffsetTrim,
			resolved.lineOffsetTrim,
			resolved.passiveScrollEnabled,
			resolved.playbackRate,
		]);
		if (key !== tickKey) {
			tickKey = key;
			tickOptions = resolved;
			rust.setTickOptions(resolved);
		}
		rust.setSnapshot(currentTimeS, resolved.isPlaying, resolved.eventCreationTime);
		sent = { timeS: currentTimeS, isPlaying: resolved.isPlaying, eventCreationTime: resolved.eventCreationTime };
		return "ok";
	}

	// Only the next song may use idle time. Never force speculative work onto a
	// busy frame with a timeout. setLyrics can consume a partially prepared song.
	type Preparation = { id: number | null };
	let pending: Preparation | null = null;
	function cancelPreparation() {
		if (!pending) return;
		if (pending.id !== null) win.cancelIdleCallback(pending.id);
		pending = null;
		rust?.cancelPreparation();
	}

	function prepareLyrics(lyrics: Lyric[], language?: string | null) {
		cancelPreparation();
		if (!rust || !attached || !lyrics.length || !win.requestIdleCallback) return noop;
		const job: Preparation = { id: null };
		const renderer = rust;
		pending = job;
		const run = (deadline: IdleDeadline) => {
			if (pending !== job) return;
			job.id = null;
			try {
				if (!renderer.prepareLyrics(lyrics, normalizeLanguage(language) || undefined, deadline)) {
					job.id = win.requestIdleCallback(run);
				}
			} catch (error) {
				cancelPreparation();
				host.log("Could not prepare upcoming lyrics", error);
			}
		};
		job.id = win.requestIdleCallback(run);
		return () => {
			if (pending === job) cancelPreparation();
		};
	}

	function applySong() {
		const { lyrics, options } = song!;
		rust!.container.dataset.loaderVisible = String(options.loaderVisible ?? false);
		automatic?.song(lyrics, options.noLyrics, undefined, options.language);
		return rust!.setLyrics(lyrics, {
			noLyrics: options.noLyrics ?? false,
			language: normalizeLanguage(options.language) || undefined,
			songwriters: options.songwriters ? [...options.songwriters] : undefined,
			songKey: options.songKey,
			slide: options.slide ?? false,
		});
	}

	return {
		prepareLyrics,
		setLyrics(lyrics, options = {}) {
			if (destroyed) {
				host.log("Lyrics were handed to a renderer that has been destroyed; nothing was built");
				return;
			}
			const nextMount = options.mount ?? mount;
			if (!nextMount) {
				throw new Error("A lyrics renderer needs a mount: give one to createLyricsRenderer or to setLyrics");
			}
			ensure(nextMount);
			song = { lyrics, options };
			edits.clear();
			const otherSong = applySong();
			cancelPreparation();
			// The last snapshot was the old song's. Carried forward, or held by a stop at zero (the
			// player between songs), it would scroll the new song to wherever the old one had got to.
			if (otherSong) view.resetClock();
		},
		setLanguage(language) {
			if (song) song.options = { ...song.options, language };
			if (!destroyed) rust?.setLanguage(normalizeLanguage(language));
		},
		setTheme(css, input) {
			if (destroyed) return false;
			lastCss = css;
			program = input;
			applyTheme();
			automatic?.theme(css);
			// The Rust renderer keeps the lyrics and rebuilds them itself.
			return false;
		},
		tick,
		relayout() {
			if (!destroyed) rust?.relayout(false);
		},
		clear() {
			cancelPreparation();
			if (destroyed || !rust) return;
			automatic?.stop();
			song = null;
			edits.clear();
			rust.clear();
			attached = false;
			sent = null;
			syncRecords();
		},
		destroy() {
			cancelPreparation();
			if (destroyed) return;
			destroyed = true;
			song = null;
			edits.clear();
			automatic?.stop();
			live.delete(view);
			listening?.removeEventListener("braccato:error", recover, true);
			for (const name of EVENTS) listening?.removeEventListener(name, onEvent);
			if (pendingPosition !== null) win.cancelAnimationFrame(pendingPosition.frame);
			rust?.destroy();
			rust?.free();
			rust = null;
			records = [];
		},
		noteUserScroll() {
			// As core: a scroll while the host shows its loader (a new source on its way) is not a reader's.
			if (destroyed || host.isLoaderActive()) return;
			rust?.noteScroll();
		},
		noteVisibilityChange() {},
		resumeAutoscroll() {
			if (!destroyed) rust?.resumeAutoscroll();
		},
		covers({ left, top, right, bottom }) {
			return !rust || !attached || rust.covers(left, top, right, bottom);
		},
		clearOnScreenLyrics() {
			cancelPreparation();
			if (destroyed || !rust || !attached) return false;
			automatic?.stop();
			song = null;
			edits.clear();
			const had = rust.clearOnScreen();
			syncRecords();
			return had;
		},
		scheduleLyricPositionUpdate(isTicking, retick) {
			if (destroyed) return;
			if (pendingPosition !== null) {
				pendingPosition.isTicking = isTicking;
				pendingPosition.retick = retick;
				return;
			}
			pendingPosition = { isTicking, retick, frame: 0 };
			pendingPosition.frame = win.requestAnimationFrame(() => {
				const { isTicking: ticking, retick: after } = pendingPosition!;
				pendingPosition = null;
				if (destroyed || !ticking()) return;
				rust?.relayout(true);
				after();
			});
		},
		retickFromPlaybackClock(buildOptions) {
			if (destroyed) return "lyrics-missing";
			const options = buildOptions(snapshot.eventCreationTime, snapshot.isPlaying);
			return tick(snapshot.timeS, options);
		},
		get container() {
			return rust && attached ? rust.container : null;
		},
		get lines() {
			return syncRecords();
		},
		get syncType() {
			return rust && attached ? (rust.syncType() as LyricSyncType) : "none";
		},
		/** The Rust renderer underneath, for `setProfiling()`, `stats()` and `takeProfile()`; null before the first `setLyrics`. */
		get renderer() {
			return rust;
		},
	};
}
