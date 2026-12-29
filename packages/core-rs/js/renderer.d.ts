// Types for js/renderer.js: `@braccato/core`'s renderer interface over the Rust renderer.
import type { Lyric, LyricPart, LyricSyncType } from "@braccato/types";
import type { Renderer } from "../pkg/braccato_core_rs.js";

export { decodeWebFont } from "../pkg/braccato_core_rs.js";
export type { Lyric, LyricPart, LyricSyncType };

/** What `load` and `loadSync` take: an address, a response, bytes, or a compiled module. */
export type WasmSource = string | URL | Request | Response | BufferSource | WebAssembly.Module;

export interface FontOptions {
	readThemeFont?: (url: string) => Promise<Uint8Array> | undefined;
	readSubset?: (url: string) => Promise<Uint8Array>;
	dictionaryUrl?: (name: string) => string;
	fonts: { url: string; match?: RegExp; family?: string }[];
	themeFonts?: { fontOrigins: string[]; stylesheetOrigins: string[] };
	/** Resolve packaged unicode subsets locally. Text must never be sent to a font provider. */
	subsets?: (text: string, language?: string) => Promise<string[]>;
	onError?: (error: unknown) => void;
}

/** Loads the wasm. Resolves once renderers can be created; later calls return the same promise. */
export function load(source?: WasmSource, fonts?: FontOptions, webglModule?: string): Promise<void>;
export namespace load {
	export const acquireBackground: typeof import("../pkg/braccato_core_rs.js").acquireBackground;
}
/** Loads the wasm from bytes or a compiled module, without waiting. */
export function loadSync(module: BufferSource | WebAssembly.Module, fonts?: FontOptions, webglModule?: string): void;
/** Whether `createLyricsRenderer` can be called. */
export function isLoaded(): boolean;

/** Forgets the last player snapshot, as a new song should. */
export function resetPlaybackClock(): void;
/** Resumes autoscroll in every view a reader scrolled away in. */
export function resumeAllAutoscroll(): void;
/**
 * A 2D copy of what the renderer drawing on `canvas` shows now, styled like it, or null when no
 * renderer here draws on it. A WebGPU canvas clones blank, so a host cloning the page uses this.
 */
export function snapshotCanvas(canvas: HTMLCanvasElement): HTMLCanvasElement | null;
/** The canvas the renderer that built `container` draws on, or null. */
export function canvasFor(container: HTMLElement): HTMLCanvasElement | null;
/** Whether `lyricElement` is a line one of this module's renderers built. */
export function ownsLine(lyricElement: Element): boolean;

export function injectTranslation(
	doc: Document,
	lyricElement: HTMLElement,
	text: string,
	language?: string | null,
): void;
export function injectRomanization(
	doc: Document,
	lyricElement: HTMLElement,
	lineData: unknown,
	text: string,
	timedRomanization?: LyricPart[] | null,
): void;
export function removeTranslation(lyricElement: HTMLElement): boolean;
export function removeRomanization(lyricElement: HTMLElement, lineData?: unknown): boolean;

export interface TickOptions {
	/** `Date.now()` when the time was read off the player; -1 (the default) when it was not. */
	eventCreationTime?: number;
	isPlaying: boolean;
	smoothScroll?: boolean;
	globalLyricOffset?: number;
	lyricOffset?: number;
	richsyncOffsetTrim?: number;
	lineOffsetTrim?: number;
	passiveScrollEnabled?: boolean;
	playbackRate?: number;
	/** Accepted for `@braccato/core` compatibility; the Rust renderer always follows paused seeks. */
	followPausedSeeks?: boolean;
	/** Accepted for `@braccato/core` compatibility. */
	countEveryUserScroll?: boolean;
}

export type AnimationTickStatus = "ok" | "lyrics-missing";

export interface StageBox {
	x: number;
	y: number;
	width: number;
	height: number;
}

export interface LyricsRendererHost {
	isViewVisible(): boolean;
	isLoaderActive(): boolean;
	syncAdState(): boolean;
	getScrollElement(): HTMLElement | null;
	setResumeAffordanceVisible(visible: boolean): void;
	seek(timeS: number): void;
	log(...args: unknown[]): void;
	onStageLayout?(box: StageBox | null): void;
	/** Accepted for `@braccato/core` compatibility; nothing is drawn to it. */
	debug?: unknown;
}

export type LyricsLayout = "scroll" | "stage";

export interface LyricsRendererOptions {
	/** Ordered TTF/OTF fallback fonts. */
	fonts?: Uint8Array[];
	document: Document;
	window: Window;
	mount?: HTMLElement;
	host?: Partial<LyricsRendererHost>;
	layout?: LyricsLayout;
}

export interface SetLyricsOptions {
	language?: string | null;
	loaderVisible?: boolean;
	noLyrics?: boolean;
	songwriters?: readonly string[];
	/** Lyrics given with the key of the song on screen are swapped into it. */
	songKey?: string;
	/** Slide a different song in while the outgoing visible words finish animating. */
	slide?: boolean;
	mount?: HTMLElement;
}

/** A word of a line. `time` and `duration` are in seconds; writing `time` moves the word. */
export interface PartData {
	lyricElement: HTMLElement;
	time: number;
	readonly duration: number;
	animations: Animation[];
}

/** A line the renderer built. `time` and `duration` are in seconds; writing `time` moves the line. */
export interface LineData {
	lyricElement: HTMLElement;
	time: number;
	readonly duration: number;
	parts: PartData[];
	isScrolled: boolean;
	isAnimationPlayStatePlaying: boolean;
	accumulatedOffsetMs: number;
	isAnimating: boolean;
	lastAnimSetupAt: number;
	isSelected: boolean;
	height: number;
	position: number;
	decorations: Map<HTMLElement, number>;
	animations: Animation[];
}

export interface LyricsRenderer {
	/** Prepare an immutable lyric array for the next setLyrics call during idle time. Returns a cancellation function. */
	prepareLyrics(lyrics: Lyric[], language?: string | null): () => void;
	setLyrics(lyrics: Lyric[], options?: SetLyricsOptions): void;
	setLanguage(language?: string | null): void;
	/** Always false: the Rust renderer keeps the lyrics and rebuilds them itself. */
	setTheme(
		css: string,
		program?: {
			rules: readonly {
				conditions: readonly string[];
				values: Record<string, string>;
				settings: Record<string, string>;
				keyframes: Record<string, readonly { offset: string; values: Record<string, string> }[]>;
			}[];
			values?: Record<string, string>;
			sync: LyricSyncType;
			playing: boolean;
			host: {
				mode: "scroll" | "stage" | "pip" | "pip-stage";
				root: number;
				fullscreen: boolean;
				stage_scale?: number;
				/** The smallest font size, in px, `"pip-stage"` lyrics scale down to. */
				stage_min_font?: number;
				reduced_motion?: boolean;
				stylized?: boolean;
			};
		},
	): boolean;
	tick(currentTimeS: number, options: TickOptions): AnimationTickStatus;
	relayout(measureLines?: boolean): void;
	clear(): void;
	destroy(): void;
	noteUserScroll(): void;
	noteVisibilityChange(): void;
	resumeAutoscroll(): void;
	/**
	 * Whether lyrics may show in `area` of the window, now or before a running scroll ends. Also true
	 * where that is not known yet.
	 */
	covers(area: { left: number; top: number; right: number; bottom: number }): boolean;
	clearOnScreenLyrics(): boolean;
	scheduleLyricPositionUpdate(isTicking: () => boolean, retick: () => void): void;
	retickFromPlaybackClock(
		buildOptions: (eventCreationTime: number, isPlaying: boolean) => TickOptions,
	): AnimationTickStatus;
	readonly container: HTMLElement | null;
	readonly lines: readonly LineData[];
	readonly syncType: LyricSyncType;
	/** The Rust renderer underneath, for `setProfiling()`, `stats()` and `takeProfile()`; null before the first `setLyrics`. */
	readonly renderer: Renderer | null;
}

/** A lyrics view with `@braccato/core`'s interface, drawn by the Rust renderer. `load()` first. */
export function createLyricsRenderer(options: LyricsRendererOptions): LyricsRenderer;
