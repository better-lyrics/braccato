// Before wasm-pack runs, check the browser adapter against the subset of the
// bindings it calls. Once pkg/ exists, its concrete declarations take precedence.
declare module "*/pkg/braccato_core_rs.js" {
	type Options = import("../js/renderer.js").SetLyricsOptions;

	export default function init(input?: { module_or_path: import("../js/renderer.js").WasmSource }): Promise<unknown>;
	export function initSync(input: { module: BufferSource | WebAssembly.Module }): unknown;
	export function acquireBackground(canvas: HTMLCanvasElement): Promise<unknown>;
	export function decodeWebFont(data: Uint8Array): Uint8Array;

	export class Renderer {
		constructor(host: HTMLElement);
		readonly canvas: HTMLCanvasElement;
		readonly backend: string | null;
		stats(): { drawnFrames: number };
		readonly container: HTMLElement;
		readonly fontFamily: string;
		readonly fontWeight: string;
		readonly generation: number;
		addDictionary(name: string, bytes: Uint8Array): void;
		clear(): void;
		cancelPreparation(): void;
		prepareLyrics(
			lyrics: import("@braccato/types").Lyric[],
			language: string | undefined,
			deadline: IdleDeadline,
		): boolean;
		clearOnScreen(): boolean;
		covers(left: number, top: number, right: number, bottom: number): boolean;
		destroy(): void;
		free(): void;
		hangRomanization(
			index: number,
			text: string | undefined,
			timed: import("@braccato/types").LyricPart[] | null,
		): boolean;
		hangTranslation(index: number, text?: string, language?: string): boolean;
		hasSong(): boolean;
		lineElements(): { element: HTMLElement; parts: string[] }[];
		lineIndex(element: Element): number;
		missingDictionaries(text: string): string[];
		noteScroll(): void;
		ownsCanvas(canvas: HTMLCanvasElement): boolean;
		relayout(settle?: boolean): void;
		resetClock(): void;
		resumeAutoscroll(): void;
		setDecorations(translations: boolean, romanizations: boolean): void;
		setFonts(files: Uint8Array[], preferCatalog?: boolean, failed?: boolean): void;
		setHidden(hidden: boolean): void;
		setHost(host: HTMLElement): void;
		setLanguage(language: string): void;
		setLayout(layout: import("../js/renderer.js").LyricsLayout): void;
		setLyrics(lyrics: import("@braccato/types").Lyric[] | null, options: Options): boolean;
		setMedia(media: HTMLMediaElement | null): void;
		setProgram(css: string, input: Parameters<import("../js/renderer.js").LyricsRenderer["setTheme"]>[1]): void;
		setScrollDetection(own: boolean): void;
		setScrollElement(element: Element | null): void;
		setSnapshot(seconds: number, playing: boolean, eventMs: number): void;
		setStart(index: number, part: number | undefined, start: number): void;
		setTheme(css: string): void;
		setTickOptions(options: import("../js/element.js").LyricsElementTickOptions): void;
		setTime(seconds: number, playing: boolean): void;
		snapshot(): HTMLCanvasElement | undefined;
		syncType(): string;
		timing(index: number, part?: number): Float64Array | undefined;
	}
}
