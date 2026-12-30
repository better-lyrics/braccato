import type { LyricsErrorDetail } from "../js/element.js";
import type { Renderer } from "../pkg/braccato_core_rs.js";

type Backend = typeof Renderer;
interface WebGLModule {
	default(input?: { module_or_path: URL }): Promise<unknown>;
	Renderer: Backend;
}

let pending: Promise<Backend> | undefined;
let moduleUrl: string | undefined;

export function configureFallback(url?: string) {
	if (url) moduleUrl = url;
}

export function recoverGpu(replace: (backend: Backend) => void) {
	let attempted = false;
	return async (event: Event) => {
		const mount = event.currentTarget!;
		if (event.target !== mount || attempted || (event as CustomEvent<LyricsErrorDetail>).detail?.phase !== "gpu")
			return;
		attempted = true;
		event.stopImmediatePropagation();
		try {
			pending ??= import(
				/* webpackIgnore: true */ moduleUrl ?? new URL("../pkg/webgl/braccato_gl.js", import.meta.url).href
			).then(async (module: WebGLModule) => {
				await module.default(
					moduleUrl
						? undefined
						: {
								module_or_path: new URL("../pkg/webgl/braccato_gl_bg.wasm", import.meta.url),
							},
				);
				return module.Renderer;
			});
			replace(await pending);
		} catch (error) {
			pending = undefined;
			mount.dispatchEvent(
				new CustomEvent("braccato:error", {
					bubbles: true,
					composed: true,
					detail: { phase: "gpu", error },
				}),
			);
		}
	};
}
