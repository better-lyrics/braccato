// The custom element around the Rust renderer. It only forwards: every property is handed to the
// renderer, which owns the DOM, the canvas and the clock. Properties written before the element
// connects (or before the wasm has loaded) are kept and applied once the renderer exists.

import type {
	Lyric,
	BraccatoLyricsElement as LyricsElement,
	LyricsElementDecorations,
	LyricsElementHost,
	LyricsElementOptions,
	LyricsElementTickOptions,
	LyricsErrorDetail,
	LyricsLayout,
} from "../js/element.js";
import { Renderer } from "../pkg/braccato_core_rs.js";
import { recoverGpu } from "./fallback.js";
import { type AutomaticFonts, newView } from "./fonts.js";
import { load } from "./renderer.js";

export { load };

const OBSERVED = ["source", "theme", "current-time", "playing", "layout"];
/** What a page can write before the element is defined, in the order they are applied again. */
const UPGRADED = [
	"fonts",
	"lyricsOptions",
	"lyrics",
	"tickOptions",
	"currentTime",
	"playing",
	"theme",
	"host",
	"layout",
	"decorations",
	"source",
] as const;

export class BraccatoLyricsElement extends HTMLElement implements LyricsElement {
	static observedAttributes = OBSERVED;

	#renderer: Renderer | null = null;
	#lyrics: Lyric[] | null = null;
	#lyricsOptions: LyricsElementOptions = {};
	#source: LyricsElement["source"] = null;
	#media: HTMLMediaElement | null = null;
	#currentTime = 0;
	#playing = false;
	#tickOptions: LyricsElementTickOptions = {};
	#theme = "";
	#fonts: Uint8Array[] | undefined;
	#automatic: AutomaticFonts | undefined;
	#host: LyricsElementHost = {};
	#decorations = { translations: true, romanizations: true };
	#layout: LyricsLayout = "scroll";
	#connecting: symbol | null = null;

	connectedCallback() {
		// A page that writes these before `customElements.define` (a lazily imported element) leaves
		// own properties that hide the accessors: they are handed to the accessors instead.
		for (const name of UPGRADED) {
			if (!Object.hasOwn(this, name)) continue;
			const value = this[name];
			delete (this as Partial<LyricsElement>)[name];
			(this as Record<typeof name, unknown>)[name] = value;
		}
		// A disconnect, or a later connect, while the wasm loads makes this connect stale.
		const generation = Symbol();
		this.#connecting = generation;
		load().then(
			() => {
				if (this.#connecting !== generation || !this.isConnected || this.#renderer) return;
				this.#recover = recoverGpu((Fallback) => {
					if (this.#connecting !== generation) return;
					this.#release();
					this.#create(Fallback);
				});
				this.addEventListener("braccato:error", this.#recover, true);
				this.#create(Renderer);
			},
			(error) => this.#emitError("connect", error),
		);
	}

	#recover: EventListener | undefined;

	#create(Backend: typeof Renderer) {
		try {
			const created = newView(Backend, this, this.#fonts);
			this.#renderer = created.renderer;
			this.#automatic = created.automatic;
		} catch (error) {
			this.#emitError("connect", error);
			return;
		}
		this.#applyAll();
	}

	disconnectedCallback() {
		this.#connecting = null;
		this.removeEventListener("braccato:error", this.#recover!, true);
		this.#release();
	}

	#release() {
		this.#automatic?.stop();
		this.#automatic = undefined;
		this.#renderer?.destroy();
		this.#renderer?.free();
		this.#renderer = null;
	}

	attributeChangedCallback(name: string, _old: string | null, value: string | null) {
		switch (name) {
			case "source":
				this.source = value;
				break;
			case "theme":
				this.theme = value ?? "";
				break;
			case "current-time": {
				const seconds = Number.parseFloat(value ?? "");
				if (Number.isFinite(seconds)) this.currentTime = seconds;
				break;
			}
			case "playing":
				this.playing = value !== null;
				break;
			case "layout":
				this.layout = value;
				break;
		}
	}

	#applyAll() {
		const renderer = this.#renderer!;
		if (this.#fonts?.length) this.fonts = this.#fonts;
		renderer.setLayout(this.#layout);
		renderer.setScrollElement(this.#host.getScrollElement?.() ?? null);
		renderer.setTheme(this.#theme);
		this.#automatic?.theme(this.#theme);
		renderer.setTickOptions(this.#tickOptions);
		renderer.setDecorations(this.#decorations.translations, this.#decorations.romanizations);
		this.#bindSource();
		renderer.setTime(this.#currentTime, this.#playing);
		if (this.#lyrics !== null) this.#applyLyrics();
	}

	#applyLyrics() {
		try {
			this.#automatic?.song(this.#lyrics ?? [], this.#lyricsOptions.noLyrics, this.#decorations);
			this.#renderer?.setLyrics(this.#lyrics, this.#lyricsOptions);
		} catch (error) {
			this.#emitError("lyrics", error);
		}
	}

	#bindSource() {
		// The element's own document and window: in an iframe or a Picture-in-Picture window, a
		// selector names that document's player, and its media elements are that window's class.
		const view = this.ownerDocument.defaultView;
		const isMedia = (node: unknown): node is HTMLMediaElement => view !== null && node instanceof view.HTMLMediaElement;
		let media: Element | null = null;
		if (typeof this.#source === "string") {
			media = this.isConnected ? this.ownerDocument.querySelector(this.#source) : null;
			if (this.#source && !media) this.#emitError("source", new Error(`No element matches ${this.#source}`));
		} else if (isMedia(this.#source)) {
			media = this.#source;
		}
		this.#media = isMedia(media) ? media : null;
		this.#renderer?.setMedia(this.#media);
	}

	#emitError(phase: LyricsErrorDetail["phase"], error: unknown) {
		queueMicrotask(() =>
			this.dispatchEvent(
				new CustomEvent("braccato:error", { bubbles: true, composed: true, detail: { phase, error } }),
			),
		);
	}

	/** The song: a `Lyric[]`. An empty array clears the view. */
	get lyrics() {
		return this.#lyrics;
	}
	set lyrics(value: Lyric[] | null) {
		this.#lyrics = value;
		this.#applyLyrics();
	}

	/** `{ noLyrics?, language?, songwriters?, songKey?, slide? }`, read by the next `lyrics` write. */
	get lyricsOptions() {
		return this.#lyricsOptions;
	}
	set lyricsOptions(value: LyricsElementOptions) {
		this.#lyricsOptions = value ?? {};
	}

	/** A media element, or a selector for one, that drives the clock. */
	get source() {
		return this.#source;
	}
	set source(value: LyricsElement["source"]) {
		this.#source = value ?? null;
		this.#bindSource();
	}

	get mediaElement() {
		return this.#renderer ? this.#media : null;
	}

	/** Playback position in seconds, for hosts that drive the clock themselves. */
	get currentTime() {
		return this.#currentTime;
	}
	set currentTime(value: number) {
		this.#currentTime = Number(value) || 0;
		this.#renderer?.setTime(this.#currentTime, this.#playing);
	}

	get playing() {
		return this.#playing;
	}
	set playing(value: boolean) {
		this.#playing = Boolean(value);
		this.#renderer?.setTime(this.#currentTime, this.#playing);
	}

	/**
	 * `{ lyricOffset?, globalLyricOffset?, richsyncOffsetTrim?, lineOffsetTrim?, playbackRate?,
	 * smoothScroll?, passiveScrollEnabled? }`.
	 */
	get tickOptions() {
		return this.#tickOptions;
	}
	set tickOptions(value: LyricsElementTickOptions) {
		this.#tickOptions = value ?? {};
		this.#renderer?.setTickOptions(this.#tickOptions);
	}

	/** A stylesheet of `--blyrics-*` properties and `blyrics-*` comment settings. */
	get theme() {
		return this.#theme;
	}
	set theme(value: string) {
		this.#theme = String(value ?? "");
		this.#renderer?.setTheme(this.#theme);
		this.#automatic?.theme(this.#theme);
	}

	/** `{ getScrollElement? }`: which element autoscroll moves. */
	get host() {
		return this.#host;
	}
	set host(value: LyricsElementHost) {
		this.#host = value ?? {};
		this.#renderer?.setScrollElement(this.#host.getScrollElement?.() ?? null);
	}

	/** `"stage"` shows only the lines being sung, bottom-anchored; anything else scrolls. */
	get layout(): LyricsLayout {
		return this.#layout;
	}
	set layout(value: string | null) {
		this.#layout = value === "stage" ? "stage" : "scroll";
		this.#renderer?.setLayout(this.#layout);
	}

	/** Which of the lyrics' own translations and romanizations to show. */
	get decorations() {
		return { ...this.#decorations };
	}
	set decorations(value: LyricsElementDecorations) {
		this.#decorations = { translations: Boolean(value?.translations), romanizations: Boolean(value?.romanizations) };
		if (this.#lyrics) this.#automatic?.song(this.#lyrics, this.#lyricsOptions.noLyrics, this.#decorations);
		this.#renderer?.setDecorations(this.#decorations.translations, this.#decorations.romanizations);
	}

	get fonts() {
		return this.#fonts ?? [];
	}
	set fonts(files: Uint8Array[]) {
		try {
			if (this.#renderer) {
				this.#renderer.setFonts(files);
			}
			this.#automatic?.stop();
			this.#automatic = undefined;
			this.#fonts = files;
		} catch (error) {
			this.#emitError("fonts", error);
		}
	}
	get renderer() {
		return this.#renderer;
	}

	get status(): LyricsElement["status"] {
		return this.#renderer ? "rendering" : "idle";
	}

	resumeAutoscroll() {
		this.#renderer?.resumeAutoscroll();
	}

	relayout() {
		this.#renderer?.relayout();
	}
}

/** Defines the element under `tag` (default `braccato-lyrics`) unless something already holds it. */
export function defineLyricsElement(tag = "braccato-lyrics") {
	if (!customElements.get(tag)) customElements.define(tag, class extends BraccatoLyricsElement {});
	return customElements.get(tag) as typeof BraccatoLyricsElement;
}
