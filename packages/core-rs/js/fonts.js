// Installed by the optional native entry only once its WebAssembly is ready. The
// small entry never imports the larger module, including in extension bundles.
let prepared = null;

export function installNative(factory) {
	prepared = factory;
}

export function nativeReady() {
	return prepared !== null;
}

export function newView(Renderer, mount, fonts) {
	if (prepared && (fonts === undefined || fonts.length)) {
		const view = prepared(mount);
		if (fonts !== undefined) view.automatic = undefined;
		return view;
	}
	return { renderer: new Renderer(mount) };
}
