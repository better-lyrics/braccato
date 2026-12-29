// Optional browser side of a BackgroundSurface. The build embeds the validated
// WGSL here, outside the lyrics bundle. Palette and brightness stay on the device.
const WARP_GRID = 40;
// Its bindings. A pipeline has only those that its entry point uses.
const SAMPLER = 0;
const SOURCE = 1;
const PARAMS = 2;
const HISTORY = 3;
const FRAME = 4;
const RESULT = 5;
const LIGHTING = 6;
const KERNEL = 7;
const INTO = 8;
const RAW = 9;
const SHIFTS = 10;
const KEPT = 11;
// Enough for a loop of 28 s at 24 frames a second and the default size.
const KEPT_BYTES = 64 << 20;
const LONGEST_LOOP_S = 60;
const shader = "__BACKGROUND_WGSL__";
const clamp = (n, low, high) => Math.max(low, Math.min(high, n));
export const cosine = (t) => 0.5 - 0.5 * Math.cos(Math.PI * clamp(t, 0, 1));

// All of Kawarp's blur passes as one matrix for each axis. Pass i samples halfway
// between the texels i and i + 1 to either side of 128, where the edges repeat. The
// more passes, the smoother the picture, and the fewer texels carry it.
export function blurKernel(passes) {
	const n = 128;
	const cells = passes < 5 ? n : passes < 8 ? 64 : 32;
	const size = passes < 8 ? n : 64;
	let weights = [];
	for (let r = 0; r < n; r++) {
		let row = new Float32Array(n);
		row[r] = 1;
		for (let pass = passes - 1; pass >= 0; pass--) {
			const next = new Float32Array(n);
			for (let k = 0; k < n; k++) {
				const w = row[k] / 4;
				next[Math.max(k - pass - 1, 0)] += w;
				next[Math.max(k - pass, 0)] += w;
				next[Math.min(k + pass, n - 1)] += w;
				next[Math.min(k + pass + 1, n - 1)] += w;
			}
			row = next;
		}
		weights.push(row);
	}
	if (size < n) {
		// Spread fewer outputs from the first row to the last. Straight lines between them
		// stay inside every curve, so move each one a little outward for half the error.
		const spread = Array.from({ length: size }, (_, r) => {
			const at = (r * (n - 1)) / (size - 1);
			const i = Math.min(Math.floor(at), n - 2);
			return weights[i].map((w, c) => w + (weights[i + 1][c] - w) * (at - i));
		});
		weights = spread.map((row, r) => {
			const before = spread[Math.max(r - 1, 0)];
			const after = spread[Math.min(r + 1, size - 1)];
			return row.map((w, c) => w - (before[c] - 2 * w + after[c]) / 16);
		});
	}
	const share = new Float32Array(n);
	const rows = weights.map((row) => {
		const sums = new Float32Array(cells);
		row.forEach((w, c) => {
			share[c] += w;
			sums[Math.floor((c * cells) / n)] += w;
		});
		return sums;
	});
	// Edge samples count more than others in the same cell.
	const step = n / cells;
	for (let c = 0; c < n; c += step) {
		const cell = share.subarray(c, c + step);
		const total = cell.reduce((sum, w) => sum + w);
		cell.forEach((w, i) => {
			cell[i] = w / total;
		});
	}
	const used = (w) => Math.abs(w) > 1e-5;
	const spans = rows.map((row) => [row.findIndex(used), row.findLastIndex(used) + 1]);
	const taps = Math.max(...spans.map(([first, end]) => end - first));
	const data = [cells, taps, ...share];
	rows.forEach((row, r) => {
		const first = Math.min(spans[r][0], cells - taps);
		data.push(first, ...row.subarray(first, first + taps));
	});
	return { cells, size, data: new Float32Array(data) };
}

// How much of the way to a pause or back to full speed the motion glides in a 60th of a second.
const PACE_DOWN = 0.03;
const PACE_UP = 0.05;
const approach = (from, to, rate, dt) => {
	const next = from + (to - from) * (1 - (1 - rate) ** (dt * 0.06));
	return Math.abs(to - next) < 0.002 ? to : next;
};

// Both renderers advance the same clock and zoom the finished picture about its center.
export function backgroundMotion(beat) {
	let pace;
	return {
		clock: 0,
		zoom: 0,
		advance(config, now, dt, animate, reduced) {
			const reactive = animate && config.reactive && beat;
			const hit = reactive ? beat(now) : 0;
			const pulse = (kind) => clamp((typeof hit === "object" ? hit?.[kind] : hit) || 0, 0, 1);
			if (reduced) pace = this.zoom = 0;
			else {
				pace = approach(pace ?? Number(animate), Number(animate), animate ? PACE_UP : PACE_DOWN, dt);
				const zoom = pulse("zoom");
				this.zoom = approach(this.zoom, zoom, zoom > this.zoom ? config.attack : config.release, dt);
			}
			const speed = config.speed * pace * (1 + pulse("speed") * (config.beatSpeed - 1));
			this.clock += (dt * speed) / 1000;
			return speed;
		},
	};
}

// Artwork and video can have different settings, so a fade between them takes these along.
export function mixLook(from, to, t) {
	const mixed = Object.fromEntries(
		["warp", "saturation", "dither", "brightness", "opacity", "beatZoom", "passes"].map((key) => [
			key,
			t === 1 ? to[key] : from[key] + (to[key] - from[key]) * t,
		]),
	);
	mixed.passes = Math.round(mixed.passes);
	return mixed;
}

// A page is often busy while it changes songs. Blends slow down for that instead of jumping ahead.
export const LONGEST_STEP_MS = 50;

// A video that loops says that it seeks, but its picture just goes on.
const LOOP_START_S = 0.5;
export const loopsOver = (video, position) =>
	video.loop && !video.paused && video.currentTime < position && video.currentTime < LOOP_START_S;

// Accept flat settings and versioned presets. Never copy arbitrary
// fields onto a GPU descriptor or apply an imported preset to user storage.
export function backgroundSettings(input, video, overrides = {}) {
	const raw = input && typeof input === "object" && !Array.isArray(input) ? input : {};
	const preset =
		(raw.version === "2.0"
			? raw.settings
			: raw.version === undefined || raw.version === 1
				? (raw.gradientSettings ?? raw)
				: null) ?? {};
	const config = { ...preset, ...overrides };
	const number = (key, fallback, min, max) => (Number.isFinite(config[key]) ? clamp(config[key], min, max) : fallback);
	const mode = (key, fallback, min, max) => number((video ? "video" : "kawarp") + key, fallback, min, max);
	const passes = Math.floor(mode("BlurPasses", 8, 0, 40));
	const speed = mode("AnimationSpeed", 1, 0, 4);
	return {
		enabled: config.enabled !== false && (!video || config.videoEnabled !== false),
		brightness: mode("Brightness", number("backgroundBrightness", 0.5, 0, 1), 0, 1),
		opacity: mode("Opacity", 1, 0, 1),
		warp: mode("WarpIntensity", 1, 0, 1),
		passes,
		speed,
		reactive: config.audioResponsive === true && (!video || config.videoAudioResponsive !== false),
		beatSpeed: number(video ? "videoBeatSpeedMultiplier" : "audioSpeedMultiplier", 4, 1, 8),
		beatZoom: number(video ? "videoBeatZoom" : "kawarpAudioScaleBoost", video ? 4 : 2.5, 0, 10) / 100,
		attack: video ? number("videoZoomAttack", 0.5, 0.01, 1) : 0.5,
		release: video ? number("videoZoomRelease", 0.12, 0.01, 1) : 0.12,
		saturation: mode("Saturation", 1.5, 0, 3),
		dither: mode("Dithering", 0.008, 0, 0.1),
		hdrDither: number("videoHdrDitheringScale", 1, 0, 2),
		gain: number("highlightGain", 1, 1, 2),
		strength:
			config.autoDimBrightArtwork === false ? 0 : number(video ? "videoDimStrength" : "autoDimStrength", 0.3, 0, 1),
		dimMs: number("videoBrightnessTransition", 150, 0, 2000),
		interval: number("videoBrightnessInterval", 100, 0, 1000),
		grid: video ? Math.round(number("videoBrightnessSampleSize", 32, 8, 64)) : 32,
		width: Math.round(number("videoSampleWidth", 208, 32, 512)),
		height: Math.round(number("videoSampleHeight", 117, 32, 512)),
		// The motion is slow and heavily blurred: at the defaults it moves a color by about
		// 4/255 at most from one 60 Hz refresh to the next. Sharper or faster motion would
		// show the steps. 0 paints on every refresh.
		drawRate: number("backgroundFrameRate", passes >= 8 && speed <= 1 ? 30 : 0, 0, Number.MAX_SAFE_INTEGER),
		rate: number("videoFrameRate", 0, 0, Number.MAX_SAFE_INTEGER),
		response: number("videoColorResponse", 250, 0, 2000),
		mediaRate: number("mediaFrameRate", 0, 0, Number.MAX_SAFE_INTEGER),
		mediaResponse: number("mediaColorResponse", 100, 0, 2000),
		stability: number("mediaColorStability", 15, 0, 100) / 100,
		sceneCut: config.mediaSceneCut !== false,
		squareGrid: Number.isFinite(config.videoBrightnessSampleSize),
		transition: number("kawarpTransitionDuration", 1000, 0, 5000),
	};
}

// A paused background has no pending animation callback. Wake it on loss
// without retaining a destroyed canvas for the lifetime of the lyrics device.
function watchLoss(device, callback) {
	const weak = new WeakRef(callback);
	device.lost.then(() => weak.deref()?.(new Error("Background device lost")));
}

// Compiles pipelines away from the GPU process's main thread, where the plain calls would hold up
// every canvas and the page.
function compiler(device) {
	device.pushErrorScope("validation");
	const module = device.createShaderModule({ label: "Braccato background", code: shader });
	// Its pipelines only tell that something is wrong with it, not what.
	const refused = device.popErrorScope().catch(() => null);
	const outputs = new Map();
	const describe = (p) => ({ p, layout: p.getBindGroupLayout(0) });
	return {
		refused,
		// One for each entry point, by its name.
		async compute(entryPoints) {
			const pipes = {};
			await Promise.all(
				entryPoints.map(async (entryPoint) => {
					const label = `Braccato ${entryPoint}`;
					pipes[entryPoint] = describe(
						await device.createComputePipelineAsync({ label, layout: "auto", compute: { module, entryPoint } }),
					);
				}),
			);
			return pipes;
		},
		// The one that paints a canvas of this format. It has a `p` once it is `ready`.
		output(format) {
			let output = outputs.get(format);
			if (!output) {
				output = {};
				output.ready = device
					.createRenderPipelineAsync({
						label: "background output",
						layout: "auto",
						vertex: { module, entryPoint: "cover" },
						fragment: { module, entryPoint: "output", targets: [{ format }] },
					})
					.then((p) => Object.assign(output, describe(p)));
				outputs.set(format, output);
			}
			return output;
		},
	};
}

// The format that the canvas will most likely get.
const canvasFormat = (win, hdr) => (hdr ? "rgba16float" : win.navigator.gpu.getPreferredCanvasFormat());

export async function createBackground(
	acquire,
	canvas,
	{
		settings,
		hdr = false,
		overrides,
		palette = false,
		render = true,
		onError,
		profile = false,
		batch = false,
		fullMap = false,
		beat,
	} = {},
) {
	// Firefox 162 has WebGPU without video frames, and refuses the shaders over them.
	if (!globalThis.GPUDevice?.prototype.importExternalTexture) throw new Error("WebGPU cannot read video here");
	const surface = await acquire(canvas);
	const device = surface.device;
	let background;
	let validation;
	let pipelines;
	try {
		pipelines = compiler(device);
		const win = canvas.ownerDocument.defaultView;
		const extended = hdr && win.matchMedia("(dynamic-range: high)").matches;
		const [pipes] = await Promise.all([
			pipelines.compute([
				"analyze",
				"artwork",
				"store",
				...(palette ? ["pick"] : []),
				...(render ? ["video", "tint", "across", "down", "displace"] : []),
			]),
			render && pipelines.output(canvasFormat(win, extended)).ready,
		]);
		device.pushErrorScope("validation");
		try {
			background = start(
				surface,
				canvas,
				pipes,
				pipelines.output,
				{ settings, hdr, overrides, palette, render, onError, profile, fullMap, beat },
				batch ? acquire.joinPresentation : undefined,
			);
		} finally {
			// Pop before yielding to any work submitted by a different surface.
			validation = await device.popErrorScope();
		}
		if (validation) throw new Error(validation.message);
		return background;
	} catch (error) {
		if (background) background.destroy();
		else surface.free();
		const refused = await pipelines?.refused;
		throw refused ? new Error(refused.message) : error;
	}
}

function start(
	surface,
	canvas,
	pipes,
	outputFor,
	{ settings, hdr, overrides, palette, render, onError, profile, fullMap, beat },
	joinPresentation,
) {
	const device = surface.device;
	const ctx = canvas.getContext("webgpu");
	const win = canvas.ownerDocument.defaultView;
	const high = win.matchMedia("(dynamic-range: high)");
	const reduced = win.matchMedia("(prefers-reduced-motion: reduce)");
	const sampler = device.createSampler({ minFilter: "linear", magFilter: "linear" });
	const uniforms = device.createBuffer({ size: 144, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST });
	const data = new Float32Array(36);
	const metrics = {
		imports: 0,
		importMs: 0,
		frames: 0,
		joined: 0,
		presentations: 0,
		throttled: 0,
		analyses: 0,
		palettes: 0,
		gpuMs: 0,
		ingestMs: 0,
		outputMs: 0,
		timings: 0,
		textureBytes: 0,
	};
	const options = backgroundSettings(settings, true, overrides);
	const bind = (pipe, resources) =>
		device.createBindGroup({
			layout: pipe.layout,
			entries: Object.entries(resources).map(([binding, resource]) => ({ binding: Number(binding), resource })),
		});
	// A video frame goes into the map, or only to its analysis.
	const { video: videoCapture, pick: videoPick, analyze, store, artwork: artCapture, displace: warp } = pipes;
	const blurPipes = [pipes.tint, pipes.across, pipes.down];
	const views = new Set();
	function texture(width, height, format = "rgba16float", usage = GPUTextureUsage.STORAGE_BINDING, viewFormats = []) {
		const tex = device.createTexture({
			size: [width, height],
			format,
			usage: GPUTextureUsage.TEXTURE_BINDING | usage,
			viewFormats,
		});
		const bytes = width * height * (format === "rgba16float" ? 8 : 4);
		metrics.textureBytes += bytes;
		const result = {
			view: tex.createView(),
			tex,
			width,
			height,
			release() {
				tex.destroy();
				views.delete(result);
				metrics.textureBytes -= bytes;
			},
		};
		views.add(result);
		return result;
	}

	const maps = [];
	function allocateMaps() {
		if (!maps.length) maps.push(texture(options.width, options.height), texture(options.width, options.height));
	}
	/** Takes a whole picture into either map. */
	function capturesOf(picture) {
		return maps.map(({ view }, i) =>
			bind(artCapture, {
				[SAMPLER]: sampler,
				[SOURCE]: picture,
				[PARAMS]: { buffer: uniforms },
				[HISTORY]: view,
				[INTO]: maps[1 - i].view,
			}),
		);
	}
	if (render) allocateMaps();
	const shifts = render && texture(WARP_GRID, WARP_GRID);
	const warpGroup = render && bind(warp, { [PARAMS]: { buffer: uniforms }, [INTO]: shifts.view });
	const analysis = device.createBuffer({
		label: "Palette and dimming",
		// Three swatches, dimming state, two held accents and scene statistics.
		size: 224,
		usage: GPUBufferUsage.STORAGE | GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_SRC | GPUBufferUsage.COPY_DST,
	});
	const analysisGroup = ({ view }) =>
		bind(analyze, {
			[SAMPLER]: sampler,
			[SOURCE]: view,
			[PARAMS]: { buffer: uniforms },
			[RESULT]: { buffer: analysis },
		});
	const raw = texture(options.width, options.height);
	const rawGroup = analysisGroup(raw);
	// An animated cover is a short loop. Bringing in its frames costs more than all the rest here,
	// as Chrome copies them whole on some systems, so only the first time around does that. Then
	// their maps are kept, until another loop comes: the next song on an album has the same cover.
	const loop = new Map();
	let loopSrc;
	// Next to its colors, a map holds the brightness that the analysis needs, at the places it looks at.
	const loopKey = () => [config.grid, config.squareGrid, source.currentSrc].join(" ");
	const kept = () => (loopSrc === loopKey() ? loop.get(moment) : undefined);
	/** Stores the map of the frame just taken in, and returns the time it is under. */
	function keep(run) {
		const bytes = 4 * raw.width * raw.height;
		if (moment === undefined || !source.loop || !(source.duration < LONGEST_LOOP_S)) return;
		if (loopSrc !== loopKey()) {
			for (const time of loop.keys()) drop(time);
			loopSrc = loopKey();
		}
		if ((loop.size + 1) * bytes > KEPT_BYTES) return;
		const map = texture(raw.width, raw.height, "rgba8unorm", GPUTextureUsage.STORAGE_BINDING, ["rgba8unorm-srgb"]);
		run(store, bind(store, { [SOURCE]: raw.view, [KEPT]: map.view }), raw.width / 8, raw.height / 8);
		loop.set(moment, { map, captures: render && capturesOf(map.view) });
		return moment;
	}
	function drop(time) {
		loop.get(time)?.map.release();
		loop.delete(time);
	}
	/** Its texture undoes the encoding for the analysis. */
	function analysisOf(entry) {
		entry.analysis ??= analysisGroup({
			view: entry.map.tex.createView({ format: "rgba8unorm-srgb", usage: GPUTextureUsage.TEXTURE_BINDING }),
		});
		return entry.analysis;
	}
	const shared = surface.palette;
	const timer =
		profile && device.features.has("timestamp-query")
			? {
					querySet: device.createQuerySet({ type: "timestamp", count: 4 }),
					resolve: device.createBuffer({ size: 32, usage: GPUBufferUsage.QUERY_RESOLVE | GPUBufferUsage.COPY_SRC }),
					result: device.createBuffer({ size: 32, usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ }),
				}
			: null;
	let output;
	let outputGroup;
	// The textures and bindings of the blur. Only another number of passes replaces them.
	let blurred;
	function configureBlur(passes) {
		if (blurred?.passes === passes) return;
		blurred?.release();
		pendingPresentation = drawing && haveMap;
		const { cells, size, data } = blurKernel(passes);
		const kernel = device.createBuffer({
			size: data.byteLength,
			usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST,
		});
		device.queue.writeBuffer(kernel, 0, data);
		const textures = [texture(cells, cells), texture(size, cells), texture(size, size)];
		const steps = [maps, [textures[0]], [textures[1]]].map((sources, i) => ({
			pipe: blurPipes[i],
			groups: sources.map(({ view }) =>
				bind(blurPipes[i], {
					...(i ? {} : { [SAMPLER]: sampler }),
					[SOURCE]: view,
					[KERNEL]: { buffer: kernel },
					[INTO]: textures[i].view,
				}),
			),
			width: textures[i].width,
			height: textures[i].height,
		}));
		blurred = {
			passes,
			kernel,
			steps,
			picture: textures[2],
			// From a place in the blur's 128 rows to one between the first and the last output.
			scale: (128 * (size - 1)) / (127 * size),
			release() {
				kernel.destroy();
				for (const t of textures) t.release();
			},
		};
		bindOutput();
	}
	function bindOutput() {
		if (!output?.p || !blurred) return;
		outputGroup = bind(output, {
			[SAMPLER]: sampler,
			[SOURCE]: blurred.picture.view,
			[PARAMS]: { buffer: uniforms },
			[LIGHTING]: { buffer: analysis },
			[SHIFTS]: shifts.view,
		});
	}
	let extended = false;
	let size = "";
	let source;
	/** What the host asked for, also while the settings turn it off. */
	let asked = [null, null];
	let playback;
	const paused = () => playback && (playback.paused || playback.ended);
	let art;
	let artGroups;
	let mapGroups;
	let video = false;
	let config = options;
	let frameId;
	let videoId;
	let disposed = false;
	let completed = 0;
	let blocked = false;
	let dirty = false;
	let haveMap = false;
	let index = 0;
	let generation = 0;
	let last = -1;
	let nextDraw = 0;
	let nextCapture = 0;
	let pendingPresentation = false;
	let imported = Number.NEGATIVE_INFINITY;
	let turn = 0;
	// The last repaint left a cover frame for the next refresh.
	let waited = false;
	// A frame came too early for the map, and no other one came since.
	let late = false;
	let lastDim = Number.NEGATIVE_INFINITY;
	let lastPalette = Number.NEGATIVE_INFINITY;
	let published = false;
	let drawing = false;
	const motionState = backgroundMotion(beat);
	let resetLight = true;
	/** The analysis may hold a dimming. */
	let dimmed = false;
	let dimUntil = 0;
	let position = -1;
	// The time of the video's current frame within it, once known.
	let moment;
	// A change of picture fades over this long, from the first frame of the next one on.
	let fadeMs = 0;
	let fadeTime;
	let faded = 1;
	let look = options;
	let lookBefore = options;
	let looping = false;
	/** Whatever is taken in next fades in over the picture there is, but no sooner than a fade that is under way. */
	function fade(ms) {
		fadeMs = Math.max(ms, faded < 1 ? fadeMs - (fadeTime ?? 0) : 0);
		fadeTime = undefined;
		faded = 0;
		lookBefore = look;
	}
	function resetAnalysis() {
		nextDraw = nextCapture = 0;
		if (published) surface.publishPalette(false);
		published = false;
		late = false;
		dimUntil = 0;
		lastDim = lastPalette = Number.NEGATIVE_INFINITY;
	}
	function whenReady({ ready }, then) {
		ready
			.then(() => {
				if (disposed) return;
				bindOutput();
				then();
			})
			.catch(fail);
	}
	const wanted = () => !!hdr && high.matches;
	function configure(range = wanted()) {
		// Reconfiguring clears the canvas, even if playback is paused.
		pendingPresentation = drawing && haveMap;
		nextDraw = 0;
		extended = surface.configure(range);
		const format = ctx.getConfiguration()?.format;
		if (!format) throw Error("Missing background canvas configuration");
		output = outputFor(format);
		if (!output.p) whenReady(output, schedule);
		bindOutput();
		size = `${canvas.width}x${canvas.height}`;
		canvas.dataset.range = extended ? "hdr" : "sdr";
	}
	// Let the host skip its fallback layer only after an opaque frame is ready.
	let visibleOpacity = 0;
	function setOpacity(opacity) {
		visibleOpacity = opacity;
		canvas.style.opacity = String(opacity);
		canvas.toggleAttribute("data-opaque", opacity === 1);
	}
	if (render) {
		setOpacity(0);
		// Tells the browser that nothing shows through the canvas, as its own alpha doesn't.
		canvas.style.backgroundColor = "#000";
		configureBlur(options.passes);
		configure();
	}
	function stopFrame() {
		if (frameId !== undefined) win.cancelAnimationFrame(frameId);
		if (videoId !== undefined) source?.cancelVideoFrameCallback(videoId);
		// Whoever stops watching no longer knows which frame the video is on.
		frameId = videoId = moment = undefined;
	}
	function schedule() {
		if (disposed || !source || blocked || canvas.ownerDocument.hidden) return;

		if (frameId === undefined) frameId = win.requestAnimationFrame(draw);
		watchVideo();
	}
	function watchVideo() {
		if (disposed || canvas.ownerDocument.hidden) return;
		if (video && !paused() && videoId === undefined && source.requestVideoFrameCallback) {
			videoId = source.requestVideoFrameCallback((_, { mediaTime }) => {
				videoId = undefined;
				// Nothing watches while the GPU is behind, so the video can be further by the next draw.
				moment = blocked ? undefined : mediaTime;
				dirty = true;
				schedule();
			});
		}
	}
	function fail(error) {
		if (disposed) return;
		destroy();
		onError?.(error);
	}
	/** Undefined while there is none to read, as before a video outside the page has played. */
	function importFrame() {
		const start = performance.now();
		try {
			return device.importExternalTexture({ source, colorSpace: "srgb" });
		} catch (error) {
			if (error.name !== "OperationError") throw error;
		} finally {
			metrics.importMs += performance.now() - start;
			metrics.imports++;
		}
	}
	/** The next frame has nothing to do with the last one. */
	function restart(ms) {
		generation++;
		imported = Number.NEGATIVE_INFINITY;
		resetAnalysis();
		position = -1;
		moment = undefined;
		dirty = true;
		fade(ms);
		schedule();
	}
	/** What was last taken in is missing. */
	function invalidate() {
		haveMap = pendingPresentation = false;
		resetLight = true;
		restart(0);
	}
	/** Goes on to the frame that the video is on, which nothing else tells about while it is paused. */
	function catchUp() {
		if (!video || position === source.currentTime) return;
		dirty = true;
		moment = undefined;
		if (faded === 1) fade(config.response);
	}
	// What the browser refuses takes the whole submission along, the lyrics' commands or these.
	function refused({ error }) {
		if (source && error instanceof GPUValidationError) invalidate();
	}
	function visibility() {
		stopFrame();
		last = -1;
		nextDraw = 0;
		if (!canvas.ownerDocument.hidden) catchUp();
		schedule();
	}
	function display() {
		if (!render) return;
		// Keep the picture until the next one can follow it at once.
		whenReady(outputFor(canvasFormat(win, wanted())), () => {
			configure();
			schedule();
		});
	}
	function playbackChanged() {
		last = -1;
		nextDraw = 0;
		if (paused()) {
			stopFrame();
			catchUp();
		}
		schedule();
	}
	function setPlayback(next) {
		if (playback === next) return;
		for (const event of ["play", "pause", "ended"]) {
			playback?.removeEventListener(event, playbackChanged);
			next?.addEventListener(event, playbackChanged);
		}
		playback = next;
	}
	function detach() {
		stopFrame();
		setPlayback(null);
		if (video)
			for (const event of ["seeking", "seeked", "emptied", "loadeddata"]) source.removeEventListener(event, changed);
		looping = false;
		art?.release();
		art = artGroups = undefined;
	}
	function changed(e) {
		if (e.type === "emptied") restart(config.transition);
		else if (e.type === "seeking") {
			looping = loopsOver(source, position);
			if (!looping) restart(config.response);
		} else if (e.type === "seeked" && !looping) restart(config.response);
		else schedule();
	}
	// Song mode paints a still cover, but its animation follows the player.
	function setSource(next, player = next?.tagName === "VIDEO" ? next : null) {
		if (disposed) return;
		asked = [next, player];
		if (next === source) {
			if (next && playback !== player) {
				setPlayback(player);
				catchUp();
				playbackChanged();
			}
			return;
		}
		detach();
		generation++;
		source = next;
		video = source?.tagName === "VIDEO";
		config = backgroundSettings(settings, video, overrides);
		drawing = render && config.enabled;
		resetAnalysis();
		if (!drawing) haveMap = pendingPresentation = false;
		if ((!source || !drawing) && visibleOpacity) setOpacity(0);
		if (!source || (!drawing && !palette)) {
			source = null;
			video = haveMap = dimmed = false;
			resetLight = true;
			return;
		}
		setPlayback(player);
		last = -1;
		nextDraw = 0;
		imported = Number.NEGATIVE_INFINITY;
		position = -1;
		dirty = true;
		fade(config.transition);
		if (video) {
			for (const event of ["seeking", "seeked", "emptied", "loadeddata"]) source.addEventListener(event, changed);
		} else {
			const width = source.naturalWidth || source.width;
			const height = source.naturalHeight || source.height;
			art = texture(width, height, "rgba8unorm", GPUTextureUsage.COPY_DST | GPUTextureUsage.RENDER_ATTACHMENT);
			device.queue.copyExternalImageToTexture({ source, flipY: true }, { texture: art.tex, colorSpace: "srgb" }, [
				width,
				height,
			]);
			allocateMaps();
			artGroups = capturesOf(art.view);
			mapGroups ??= maps.map(analysisGroup);
		}
		schedule();
	}
	/** Takes other overrides without a new canvas. Only the size of the samples stays. */
	function setOverrides(next) {
		if (disposed) return;
		overrides = next;
		const [again, player] = asked;
		if (!source) return setSource(again, player);
		const was = config;
		config = backgroundSettings(settings, video, overrides);
		// Turned on or off, or with nothing drawn yet: start over with the same source.
		if (config.enabled !== was.enabled) {
			setSource(null);
			setSource(again, player);
			return;
		}
		look = mixLook(lookBefore, config, faded);
		if (drawing) configureBlur(look.passes);
		lastDim = Number.NEGATIVE_INFINITY;
		nextDraw = nextCapture = 0;
		dirty = true;
		schedule();
	}
	// The queries of a pass that this submission didn't run hold an earlier time.
	async function record(capture, present) {
		await timer.result.mapAsync(GPUMapMode.READ);
		const t = new BigUint64Array(timer.result.getMappedRange());
		const ingest = capture ? Number(t[1] - t[0]) / 1e6 : 0;
		const output = present ? Number(t[3] - t[2]) / 1e6 : 0;
		metrics.ingestMs += ingest;
		metrics.outputMs += output;
		metrics.gpuMs += ingest + output;
		metrics.timings++;
		timer.result.unmap();
	}
	// The lyric pass can arrive on either side of our RAF. If we drew
	// first, move the next callback behind the lyric callback. If the
	// lyrics stop, that callback continues rendering independently.
	function prepare(encoder) {
		if (frameId === undefined || disposed || canvas.ownerDocument.hidden) return;
		const now = canvas.ownerDocument.timeline.currentTime;
		if (now == null) return;
		win.cancelAnimationFrame(frameId);
		frameId = undefined;
		if (now <= last) {
			queueMicrotask(schedule);
			return;
		}
		return draw(now, true, encoder);
	}
	function draw(now, joined = false, sharedEncoder = null) {
		frameId = undefined;
		if (metrics.frames - completed >= 4) {
			metrics.throttled++;
			blocked = true;
			return;
		}
		try {
			if (surface.lost) throw Error("Background device lost");
			if (render && size !== `${canvas.width}x${canvas.height}`) {
				// While the display changes, the output for its new range may still be on its way.
				configure(outputFor(canvasFormat(win, wanted())).p ? wanted() : extended);
			}
			// Until the video has a frame, the picture before it stays and moves on.
			const unread = video && (source.readyState < 2 || source.seeking || !source.videoWidth);
			if (unread && !haveMap) return;
			const dt = last < 0 ? 0 : clamp(now - last, 0, 100);
			last = now;
			const animate = drawing && !reduced.matches && !paused();
			const speed = motionState.advance(config, now, dt, animate, reduced.matches);
			if (video && !source.requestVideoFrameCallback && position !== source.currentTime) dirty = true;
			// Bound both the warp and captures for this canvas. Lyric colors
			// can still sample a new video frame between presentations.
			const period = config.drawRate ? 1000 / config.drawRate : 0;
			const due = !period || !haveMap || now + 0.5 >= nextDraw;
			const motion =
				drawing &&
				((((animate && config.speed) || speed) && (config.warp || config.dither)) ||
					(config.beatZoom && ((animate && config.reactive && beat) || motionState.zoom)));
			// With refreshes to spare, take in the cover on one that doesn't paint. After a
			// repaint that is the next one, unless the canvas changes on every refresh.
			const wait = !waited && due && haveMap && motion && dt > 0 && period > 1.5 * dt;
			waited = wait && dirty;
			const fresh = dirty && !wait && !unread;
			const elapsed = now - imported;
			// Capture alongside palette analysis, even between display ticks.
			// Keep the filtered map until presentation instead of importing twice.
			const capturePeriod = Math.max(period, video && config.rate ? 1000 / config.rate : 0);
			// Newer frames replace one that came too early. If none do, the video stays on it.
			const overdue = late && !dirty && !unread && elapsed >= 2 * capturePeriod;
			// A frame almost a refresh early is on time: the next chance may be much too late.
			const ready = now + Math.max(0.5, 0.9 * dt) >= nextCapture;
			let capture = (fresh || overdue) && (drawing ? ready : palette && !video);
			const age = now - lastPalette;
			let publish = palette && fresh && (video ? !config.mediaRate || age >= 1000 / config.mediaRate - 1 : capture);
			if (video && (fresh || overdue)) {
				late = drawing && !capture;
				dirty = late && faded < 1;
			}
			const hadMap = haveMap;
			const again = video && (capture || publish) ? kept() : undefined;
			const external = video && (capture || publish) && !again ? importFrame() : undefined;
			const taking = again || external;
			if (video && !taking) capture = publish = false;
			const present =
				drawing && due && output.p && (capture || (haveMap && (pendingPresentation || motion || dimUntil)));
			function continueAnimation() {
				watchVideo();
				if (
					((dirty || late) && !unread) ||
					pendingPresentation ||
					motion ||
					dimUntil ||
					(video && !paused() && !source.requestVideoFrameCallback)
				)
					schedule();
			}
			if (!capture && !present && !publish) {
				// Stay behind the lyrics, which ask for their next frame once this returns.
				if (joined) queueMicrotask(continueAnimation);
				else continueAnimation();
				return;
			}
			const timed = (present || capture) && timer && timer.result.mapState === "unmapped";
			const stamp = (first, last) =>
				timed ? { querySet: timer.querySet, beginningOfPassWriteIndex: first, endOfPassWriteIndex: last } : undefined;
			let response = 1;
			let frame;
			let added;
			// Keep video imports in their own command buffer, submitted alongside the lyrics.
			const own = external || !sharedEncoder;
			const encoder = own ? device.createCommandEncoder() : sharedEncoder;
			if (external) {
				frame = bind(capture ? videoCapture : videoPick, {
					[SAMPLER]: sampler,
					[PARAMS]: { buffer: uniforms },
					[FRAME]: external,
					[RAW]: raw.view,
					...(capture ? { [HISTORY]: maps[index].view, [INTO]: maps[1 - index].view } : {}),
				});
			}
			if (taking) {
				position = source.currentTime;
				// Colors for the lyrics alone do not bring a fade any further.
				dirty = drawing && !capture && faded < 1;
			}
			const longest = Math.max(LONGEST_STEP_MS, 1.5 * capturePeriod);
			if (capture && faded < 1) {
				fadeTime = fadeTime === undefined ? 0 : fadeTime + clamp(elapsed, 0, longest);
				const next = drawing && haveMap && fadeMs ? cosine(fadeTime / fadeMs) : 1;
				response = (next - faded) / (1 - faded);
				faded = next;
				// A fade goes on without new frames. Only a new one tells what time it is from.
				dirty = faded < 1;
				if (dirty) moment = undefined;
			} else if (capture) {
				dirty = false;
				if (video)
					response = haveMap && config.response ? 1 - Math.exp(-Math.min(elapsed, longest) / config.response) : 1;
			}
			look = mixLook(lookBefore, config, faded);
			if (drawing) configureBlur(look.passes);
			const dim =
				drawing &&
				capture &&
				(config.strength > 0 || dimmed) &&
				(now - lastDim >= config.interval - 1 || ((!video || paused()) && !dirty));
			const duration = config.dimMs;
			const cleared = resetLight;
			const wasDimmed = dimmed;
			if (resetLight) {
				encoder.clearBuffer(analysis);
				resetLight = false;
			}
			// Little blur or a short memory would show single samples as flicker, and so would a loop.
			const whole = (video && source.loop) || config.passes < 8 || response > 0.2;
			let p;
			const run = (pipe, group, x = 1, y = 1) => {
				p.setPipeline(pipe.p);
				p.setBindGroup(0, group);
				p.dispatchWorkgroups(Math.ceil(x), Math.ceil(y));
			};
			if (capture || publish) {
				p = encoder.beginComputePass({ timestampWrites: capture ? stamp(0, 1) : undefined });
				const [width, height] = [options.width / 8, options.height / 8];
				if (external) {
					run(capture ? videoCapture : videoPick, frame, width, height);
					added = keep(run);
				} else if (capture) run(artCapture, (again?.captures ?? artGroups)[index], width, height);
				if (capture) {
					index = 1 - index;
					haveMap = true;
					imported = now;
					nextCapture = Math.max(nextCapture + capturePeriod, now);
					pendingPresentation = drawing;
				}
				// Analyze a video's own frame, never the smoothed map.
				if (dim || publish) {
					run(analyze, again ? analysisOf(again) : video ? rawGroup : mapGroups[index]);
					metrics.analyses++;
				}
				p.end();
			}
			if (publish) {
				encoder.copyBufferToBuffer(analysis, 0, shared, 0, 48);
				metrics.palettes++;
			}
			if (dim) {
				lastDim = now;
				dimmed = config.strength > 0;
				dimUntil = duration ? now + duration : 0;
			}
			const blend = !video || !published || !config.mediaResponse ? 1 : 1 - Math.exp(-age / config.mediaResponse);
			if (publish) lastPalette = now;
			const wide = video && palette && !config.squareGrid;
			const gridWidth = wide ? (fullMap ? options.width : 64) : config.grid;
			const gridHeight = wide ? (fullMap ? options.height : 36) : config.grid;
			const samples = gridWidth * gridHeight;
			// A picture stays for a whole period, so paint the moment in the middle of it.
			const ahead = dt ? (Math.max(period - dt, 0) * speed) / 2000 : 0;
			const scale = blurred?.scale ?? 1;
			data.set([
				motionState.clock + ahead,
				look.warp,
				look.saturation,
				look.dither * (extended ? config.hdrDither : 1),
				response,
				Number(video),
				extended ? config.gain : 1,
				Number(extended),
				gridWidth,
				samples,
				Math.floor(samples * 0.9),
				1 / gridWidth,
				1 / options.width,
				1 / options.height,
				1 / canvas.width,
				1 / canvas.height,
				now,
				duration,
				dim ? config.strength : -1,
				publish ? blend : -1,
				1 / gridHeight,
				video && published ? config.stability : 0,
				Number(video && published && config.sceneCut),
				video ? (palette ? 4 : 1) + (source.loop ? 4 : 0) : -1,
				look.brightness,
				Number(whole),
				(turn % 2 ? -0.25 : 0.25) / options.width,
				(turn % 3 ? -0.25 : 0.25) / options.height,
				scale,
				0.5 * (1 - scale),
				(WARP_GRID - 1) / WARP_GRID,
				0.5 / WARP_GRID,
				1 + motionState.zoom * look.beatZoom,
				Number(!hadMap),
			]);
			// An import for the palette alone must not skip a place for the map.
			if (external && (capture || !drawing)) turn = (turn + 1) % 4;
			device.queue.writeBuffer(uniforms, 0, data);
			if (present) {
				p = encoder.beginComputePass({ timestampWrites: stamp(2) });
				run(warp, warpGroup, WARP_GRID / 8, WARP_GRID / 8);
				// Blur a new map here and not where it was taken in, for two refreshes with less to do each.
				if (pendingPresentation)
					for (const { pipe, groups, width, height } of blurred.steps)
						run(pipe, groups[index % groups.length], width / 8, height / 8);
				p.end();
				pendingPresentation = false;
				if (now >= dimUntil) dimUntil = 0;
				const view = ctx.getCurrentTexture().createView();
				p = encoder.beginRenderPass({
					colorAttachments: [{ view, loadOp: "clear", storeOp: "store", clearValue: [0, 0, 0, 1] }],
					timestampWrites: stamp(undefined, 3),
				});
				p.setPipeline(output.p);
				p.setBindGroup(0, outputGroup);
				p.draw(3);
				p.end();
				// Keep fractional periods across refresh ticks, discarding missed frames.
				nextDraw = (now - nextDraw >= period ? now : nextDraw) + period;
			}
			if (timed) {
				encoder.resolveQuerySet(timer.querySet, 0, 4, timer.resolve, 0);
				encoder.copyBufferToBuffer(timer.resolve, 0, timer.result, 0, 32);
			}
			const buffer = own ? encoder.finish() : undefined;
			const batch = joined ? { buffer, submitted: false } : null;
			if (!batch) device.queue.submit([buffer]);
			const token = generation;
			function submitted() {
				if (disposed) return;
				// A rejected lyric pass falls back to a separate encoder. Its
				// discarded background must be recaptured before publication.
				if (batch && !batch.submitted) {
					drop(added);
					if (generation !== token) return;
					if (!hadMap) return invalidate();
					// The map before this one still holds the picture.
					if (capture) index = 1 - index;
					resetLight ||= cleared;
					dimmed = wasDimmed;
					lastDim = lastPalette = Number.NEGATIVE_INFINITY;
					nextDraw = nextCapture = 0;
					pendingPresentation = drawing;
					dirty = true;
					schedule();
					return;
				}
				if (batch) metrics.joined++;
				if (present) metrics.presentations++;
				const serial = ++metrics.frames;
				// A completion covers all earlier commands on this queue. A
				// checkpoint every other frame bounds the backlog without
				// requiring a browser round trip for every presentation.
				if (serial % 2 === 0)
					device.queue.onSubmittedWorkDone().then(() => {
						completed = Math.max(completed, serial);
						if (blocked) {
							blocked = false;
							schedule();
						}
					}, fail);
				if (publish && generation === token) {
					published = true;
					surface.publishPalette(true);
				}
				if (timed) record(capture, present).catch(fail);
				if (generation !== token || !source) return;
				if (present && look.opacity !== visibleOpacity) setOpacity(look.opacity);
				continueAnimation();
			}
			// Publish only once the combined submission has reached the queue.
			if (joined) queueMicrotask(submitted);
			else submitted();
			return batch;
		} catch (error) {
			fail(error);
		}
	}
	function destroy() {
		if (disposed) return;
		disposed = true;
		leave?.();
		detach();
		device.removeEventListener("uncapturederror", refused);
		high.removeEventListener("change", display);
		reduced.removeEventListener("change", visibility);
		canvas.ownerDocument.removeEventListener("visibilitychange", visibility);
		for (const view of views) view.release();
		blurred?.kernel.destroy();
		uniforms.destroy();
		resetAnalysis();
		analysis.destroy();
		timer?.querySet.destroy();
		timer?.resolve.destroy();
		timer?.result.destroy();
		if (render) {
			setOpacity(0);
			ctx.unconfigure();
		}
		surface.free();
	}
	const leave = joinPresentation?.(device, prepare);
	watchLoss(device, fail);
	device.addEventListener("uncapturederror", refused, { once: true });
	high.addEventListener("change", display);
	reduced.addEventListener("change", visibility);
	canvas.ownerDocument.addEventListener("visibilitychange", visibility);
	return { setSource, setOverrides, destroy, metrics, resize: display };
}
