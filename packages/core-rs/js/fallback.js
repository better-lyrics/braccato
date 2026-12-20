let pending;
let moduleUrl;

export function configureFallback(url) {
	if (url) moduleUrl = url;
}

export function recoverGpu(replace) {
	let attempted = false;
	return async (event) => {
		const mount = event.currentTarget;
		if (event.target !== mount || attempted || event.detail?.phase !== "gpu") return;
		attempted = true;
		event.stopImmediatePropagation();
		try {
			pending ??= import(
				/* webpackIgnore: true */ moduleUrl ?? new URL("../pkg/webgl/braccato_gl.js", import.meta.url).href
			).then(async (module) => {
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
