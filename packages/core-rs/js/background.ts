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
const clamp = (n: number, low: number, high: number) => Math.max(low, Math.min(high, n));
function decodeModule(base64: string) {
	const native = (Uint8Array as typeof Uint8Array & { fromBase64?: (text: string) => Uint8Array<ArrayBuffer> })
		.fromBase64;
	if (native) return native(base64);
	const binary = atob(base64);
	const data = new Uint8Array(binary.length);
	for (let i = 0; i < data.length; i++) data[i] = binary.charCodeAt(i);
	return data;
}
const { memory } = wasm_bindgen.initSync({ module: decodeModule("__BACKGROUND_WASM__") });
export const { GlBackground, GpuBackground, Pass } = wasm_bindgen;

// A memory growth detaches all old views, including ones held by other backgrounds.
export function glUniforms(offset: number, previous?: Float32Array) {
	return previous?.buffer === memory.buffer ? previous : new Float32Array(memory.buffer, offset, 12);
}

export const loopsOver = (video: HTMLVideoElement, position: number) =>
	video.loop && !video.paused && video.currentTime < position && video.currentTime < 0.5;

export type Source = HTMLImageElement | HTMLCanvasElement | HTMLVideoElement;
export function blurKernel(passes: number) {
	const data = wasm_bindgen.blurKernel(passes);
	return { cells: data[0], size: wasm_bindgen.blurSize(passes), data };
}

type MotionSettings = Pick<
	ReturnType<typeof backgroundSettings>,
	"speed" | "beatSpeed" | "attack" | "release" | "reactive"
>;
export function backgroundMotion(beat?: BackgroundOptions["beat"]) {
	const motion = new wasm_bindgen.BackgroundMotion();
	return {
		get clock() {
			return motion.clock;
		},
		get zoom() {
			return motion.zoom;
		},
		advance(c: MotionSettings, now: number, dt: number, animate: boolean, reduced: boolean) {
			const hit = animate && c.reactive && beat ? beat(now) || 0 : 0;
			return motion.advance(
				c.speed,
				c.beatSpeed,
				c.attack,
				c.release,
				dt,
				animate,
				reduced,
				typeof hit === "object" ? hit.speed || 0 : hit,
				typeof hit === "object" ? hit.zoom || 0 : hit,
			);
		},
	};
}
type Preset = Record<string, unknown>;
export interface BackgroundOptions {
	settings?: Preset;
	overrides?: Preset;
	beat?: (now: number) => number | { speed?: number; zoom?: number };
	onError?: (error: unknown) => void;
	hdr?: boolean;
	render?: boolean;
	palette?: boolean;
	profile?: boolean;
	batch?: boolean;
	fullMap?: boolean;
}
interface Surface {
	device: GPUDevice;
	palette: GPUBuffer;
	lost: boolean;
	configure(extended: boolean): boolean;
	publishPalette(enabled: boolean): void;
	free(): void;
}
type Batch = { buffer?: GPUCommandBuffer; submitted: boolean };
type Join = (device: GPUDevice, prepare: (encoder: GPUCommandEncoder) => Batch | null | undefined) => () => void;
type Acquire = ((canvas: HTMLCanvasElement) => Promise<Surface>) & { joinPresentation?: Join };
type Pipe = { p: GPUComputePipeline; layout: GPUBindGroupLayout };
type Output = { p?: GPURenderPipeline; layout?: GPUBindGroupLayout; ready: Promise<unknown> };

// Accept flat settings and versioned presets. Never copy arbitrary
// fields onto a GPU descriptor or apply an imported preset to user storage.
export function backgroundSettings(input: Preset | undefined, video: boolean, overrides: Preset = {}) {
	const raw = input && typeof input === "object" && !Array.isArray(input) ? input : {};
	const preset =
		(raw.version === "2.0"
			? raw.settings
			: raw.version === undefined || raw.version === 1
				? (raw.gradientSettings ?? raw)
				: null) ?? {};
	const config: Preset = { ...preset, ...overrides };
	const number = (key: string, fallback: number, min: number, max: number) =>
		Number.isFinite(config[key]) ? clamp(config[key] as number, min, max) : fallback;
	const mode = (key: string, fallback: number, min: number, max: number) =>
		number((video ? "video" : "kawarp") + key, fallback, min, max);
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
function watchLoss(device: GPUDevice, callback: (error: unknown) => void) {
	const weak = new WeakRef(callback);
	device.lost.then(() => weak.deref()?.(new Error("Background device lost")));
}

// Compiles pipelines away from the GPU process's main thread, where the plain calls would hold up
// every canvas and the page.
function compiler(device: GPUDevice) {
	device.pushErrorScope("validation");
	const module = device.createShaderModule({ label: "Braccato background", code: "__BACKGROUND_WGSL__" });
	// Its pipelines only tell that something is wrong with it, not what.
	const refused = device.popErrorScope().catch(() => null);
	const outputs = new Map<GPUTextureFormat, Output>();
	const describe = <T extends GPURenderPipeline | GPUComputePipeline>(p: T) => ({ p, layout: p.getBindGroupLayout(0) });
	return {
		refused,
		// One for each entry point, by its name.
		async compute(entryPoints: string[]) {
			const pipes: Record<string, Pipe> = {};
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
		output(format: GPUTextureFormat) {
			let output = outputs.get(format);
			if (!output) {
				output = {} as Output;
				output.ready = device
					.createRenderPipelineAsync({
						label: "background output",
						layout: "auto",
						vertex: { module, entryPoint: "cover" },
						fragment: { module, entryPoint: "output", targets: [{ format }] },
					})
					.then((p) => Object.assign(output!, describe(p)));
				outputs.set(format, output);
			}
			return output;
		},
	};
}

// The format that the canvas will most likely get.
const canvasFormat = (win: Window, hdr: boolean): GPUTextureFormat =>
	hdr ? "rgba16float" : win.navigator.gpu.getPreferredCanvasFormat();

export async function createBackground(
	acquire: Acquire,
	canvas: HTMLCanvasElement,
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
	}: BackgroundOptions = {},
) {
	// Firefox 162 has WebGPU without video frames, and refuses the shaders over them.
	if (!globalThis.GPUDevice?.prototype.importExternalTexture) throw new Error("WebGPU cannot read video here");
	const surface = await acquire(canvas);
	const device = surface.device;
	let background: ReturnType<typeof start> | undefined;
	let validation: GPUError | null;
	let pipelines: ReturnType<typeof compiler> | undefined;
	try {
		pipelines = compiler(device);
		const win = canvas.ownerDocument.defaultView!;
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
	surface: Surface,
	canvas: HTMLCanvasElement,
	pipes: Record<string, Pipe>,
	outputFor: (format: GPUTextureFormat) => Output,
	{
		settings,
		hdr,
		overrides,
		palette = false,
		render = true,
		onError,
		profile,
		fullMap = false,
		beat,
	}: BackgroundOptions,
	joinPresentation?: Join,
) {
	const device = surface.device;
	const ctx = canvas.getContext("webgpu")!;
	const win = canvas.ownerDocument.defaultView!;
	const high = win.matchMedia("(dynamic-range: high)");
	const reduced = win.matchMedia("(prefers-reduced-motion: reduce)");
	const sampler = device.createSampler({ minFilter: "linear", magFilter: "linear" });
	const uniforms = device.createBuffer({ size: 144, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST });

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
	const bind = (pipe: Pipe | Output, resources: Record<number, GPUBindingResource | undefined>) =>
		device.createBindGroup({
			layout: pipe.layout!,
			entries: Object.entries(resources).map(([binding, resource]) => ({
				binding: Number(binding),
				resource: resource!,
			})),
		});
	// A video frame goes into the map, or only to its analysis.
	const { video: videoCapture, pick: videoPick, analyze, store, artwork: artCapture, displace: warp } = pipes;
	const blurPipes = [pipes.tint, pipes.across, pipes.down];
	type Texture = ReturnType<typeof texture>;
	const views = new Set<Texture>();
	function texture(
		width: number,
		height: number,
		format: GPUTextureFormat = "rgba16float",
		usage: GPUTextureUsageFlags = GPUTextureUsage.STORAGE_BINDING,
		viewFormats: GPUTextureFormat[] = [],
	) {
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

	const maps: Texture[] = [];
	function allocateMaps() {
		if (!maps.length) maps.push(texture(options.width, options.height), texture(options.width, options.height));
	}
	/** Takes a whole picture into either map. */
	function captureOf(picture: GPUTextureView, i: number) {
		return bind(artCapture, {
			[SAMPLER]: sampler,
			[SOURCE]: picture,
			[PARAMS]: { buffer: uniforms },
			[HISTORY]: maps[i].view,
			[INTO]: maps[1 - i].view,
		});
	}
	if (render) allocateMaps();
	const shifts = render ? texture(WARP_GRID, WARP_GRID) : undefined;
	const warpGroup = render && bind(warp, { [PARAMS]: { buffer: uniforms }, [INTO]: shifts!.view });
	const analysis = device.createBuffer({
		label: "Palette and dimming",
		// Three swatches, dimming state, two held accents and scene statistics.
		size: 224,
		usage: GPUBufferUsage.STORAGE | GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_SRC | GPUBufferUsage.COPY_DST,
	});
	const analysisGroup = ({ view }: { view: GPUTextureView }) =>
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
	// their maps stay warm across short gaps between songs with the same cover.
	type Kept = { map: Texture; captures?: GPUBindGroup[]; analysis?: GPUBindGroup };
	const loop = new Map<number, Kept>();
	let loopExpiry: number | undefined;
	let loopSrc: string | undefined;
	let loopGrid: number | undefined;
	let loopSquare: boolean | undefined;
	const matchesLoop = (video: HTMLVideoElement) =>
		loopSrc === video.currentSrc && loopGrid === config.grid && loopSquare === config.squareGrid;
	function clearLoop() {
		win.clearTimeout(loopExpiry);
		loopExpiry = undefined;
		for (const time of loop.keys()) drop(time);
		loopSrc = undefined;
	}
	// Keep a cover across a brief gap between tracks on the same album.
	function expireLoop() {
		if (!loop.size) return;
		win.clearTimeout(loopExpiry);
		loopExpiry = win.setTimeout(() => {
			loopExpiry = undefined;
			if (!video?.loop || !matchesLoop(video)) clearLoop();
		}, 15000);
	}
	function keep() {
		if (!video || moment === undefined || !video.loop || !(video.duration < LONGEST_LOOP_S)) return;
		if (!matchesLoop(video)) {
			loopGrid = config.grid;
			loopSquare = config.squareGrid;
			clearLoop();
			loopSrc = video.currentSrc;
		}
		if ((loop.size + 1) * 4 * raw.width * raw.height > KEPT_BYTES) return;
		const map = texture(raw.width, raw.height, "rgba8unorm", GPUTextureUsage.STORAGE_BINDING, ["rgba8unorm-srgb"]);
		run(store, bind(store, { [SOURCE]: raw.view, [KEPT]: map.view }), raw.width / 8, raw.height / 8);
		loop.set(moment, { map, captures: render ? [] : undefined });
		return moment;
	}
	function drop(time?: number) {
		if (time !== undefined) {
			loop.get(time)?.map.release();
			loop.delete(time);
		}
	}
	function analysisOf(entry: Kept) {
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
	let output: Output | undefined;
	let outputGroup: GPUBindGroup;
	type Step = { pipe: Pipe; groups: GPUBindGroup[]; width: number; height: number };
	let blurred: { kernel: GPUBuffer; steps: Step[]; picture: Texture; release(): void } | undefined;
	function configureBlur(cells: number, size: number, data: Float32Array<ArrayBuffer>) {
		blurred?.release();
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
			kernel,
			steps,
			picture: textures[2],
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
			[SHIFTS]: shifts!.view,
		});
	}
	let extended = false;
	let canvasWidth = 0;
	let canvasHeight = 0;
	let source: Source | null = null;
	let asked: [Source | null, HTMLMediaElement | null] = [null, null];
	let looping = false;
	let playback: HTMLMediaElement | null = null;
	const paused = () => !!(playback && (playback.paused || playback.ended));
	let art: Texture | undefined;
	let artGroups: GPUBindGroup[] | undefined;
	let mapGroups: GPUBindGroup[] | undefined;
	let video: HTMLVideoElement | null = null;
	let config = options;
	let frameId: number | undefined;
	let videoId: number | undefined;
	let disposed = false;
	let completed = 0;
	let blocked = false;
	let generation = 0;
	let published = false;
	let drawing = false;
	let position = -1;
	let moment: number | undefined;
	function resetAnalysis() {
		if (published) surface.publishPalette(false);
		published = false;
	}
	function whenReady({ ready }: Output, then: () => void) {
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
		state.resize();
		extended = surface.configure(range);
		const format = ctx.getConfiguration()?.format;
		if (!format) throw Error("Missing background canvas configuration");
		output = outputFor(format);
		if (!output.p) whenReady(output, schedule);
		bindOutput();
		canvasWidth = canvas.width;
		canvasHeight = canvas.height;
		canvas.dataset.range = extended ? "hdr" : "sdr";
	}
	// Let the host skip its fallback layer only after an opaque frame is ready.
	let visibleOpacity = 0;
	function setOpacity(opacity: number) {
		visibleOpacity = opacity;
		canvas.style.opacity = String(opacity);
		canvas.toggleAttribute("data-opaque", opacity === 1);
	}
	function stopFrame() {
		if (frameId !== undefined) win.cancelAnimationFrame(frameId);
		if (videoId !== undefined) video?.cancelVideoFrameCallback(videoId);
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
		if (video && !paused() && videoId === undefined && typeof video.requestVideoFrameCallback === "function") {
			videoId = video.requestVideoFrameCallback((_, { mediaTime }) => {
				videoId = undefined;
				// Nothing watches while the GPU is behind, so the video can be further by the next draw.
				moment = blocked ? undefined : mediaTime;
				state.mark();
				schedule();
			});
		}
	}
	function fail(error: unknown) {
		if (disposed) return;
		destroy();
		onError?.(error);
	}
	function restart(ms?: number) {
		generation++;
		if (ms === undefined) state.invalidate();
		else state.restart(ms);
		resetAnalysis();
		position = -1;
		moment = undefined;
		schedule();
	}
	// What the browser refuses takes the whole submission along, the lyrics' commands or these.
	function refused({ error }: GPUUncapturedErrorEvent) {
		if (source && error instanceof GPUValidationError) restart();
	}
	function catchUp() {
		if (video && position !== video.currentTime) {
			moment = undefined;
			state.catch_up();
		}
	}
	function visibility() {
		stopFrame();
		state.wake();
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
		state.wake();
		if (paused()) {
			stopFrame();
			catchUp();
		}
		schedule();
	}
	function setPlayback(next: HTMLMediaElement | null) {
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
			for (const event of ["seeking", "seeked", "emptied", "loadeddata"]) video.removeEventListener(event, changed);
		looping = false;
		if (disposed) clearLoop();
		else if (video) expireLoop();
		art?.release();
		art = artGroups = undefined;
	}
	function changed(e: Event) {
		if (e.type === "emptied") {
			expireLoop();
			restart(config.transition);
		} else if (e.type === "seeking" && video) {
			looping = loopsOver(video, position);
			if (!looping) restart(config.response);
		} else if (e.type === "seeked" && !looping) restart(config.response);
		else schedule();
	}
	// Song mode paints a still cover, but its animation follows the player.
	function setSource(
		next: Source | null,
		player: HTMLMediaElement | null = next?.tagName === "VIDEO" ? (next as HTMLVideoElement) : null,
	) {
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
		video = source?.tagName === "VIDEO" ? (source as HTMLVideoElement) : null;
		config = backgroundSettings(settings, !!video, overrides);
		drawing = render && config.enabled;
		resetAnalysis();
		state.source(config, !!video, !!source && (drawing || palette), drawing);
		if ((!source || !drawing) && visibleOpacity) setOpacity(0);
		if (!source || (!drawing && !palette)) {
			source = null;
			video = null;
			return;
		}
		setPlayback(player);
		position = -1;
		if (video) {
			for (const event of ["seeking", "seeked", "emptied", "loadeddata"]) video.addEventListener(event, changed);
		} else {
			const width = ("naturalWidth" in source && source.naturalWidth) || source.width;
			const height = ("naturalHeight" in source && source.naturalHeight) || source.height;
			art = texture(width, height, "rgba8unorm", GPUTextureUsage.COPY_DST | GPUTextureUsage.RENDER_ATTACHMENT);
			device.queue.copyExternalImageToTexture({ source, flipY: true }, { texture: art.tex, colorSpace: "srgb" }, [
				width,
				height,
			]);
			allocateMaps();
			artGroups = maps.map((_, i) => captureOf(art!.view, i));
			mapGroups ??= maps.map(analysisGroup);
		}
		schedule();
	}
	function setOverrides(next: Preset) {
		if (disposed) return;
		overrides = next;
		const [again, player] = asked;
		if (!source) return setSource(again, player);
		const was = config;
		config = backgroundSettings(settings, !!video, overrides);
		if (was.enabled !== config.enabled) {
			setSource(null);
			setSource(again, player);
			return;
		}
		state.change(config);
		schedule();
	}
	// The queries of a pass that this submission didn't run hold an earlier time.
	async function record(capture: boolean, present: boolean) {
		if (!timer) return;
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
	function prepare(encoder: GPUCommandEncoder) {
		if (frameId === undefined || disposed || canvas.ownerDocument.hidden) return;
		const now = canvas.ownerDocument.timeline.currentTime;
		if (now == null) return;
		win.cancelAnimationFrame(frameId);
		frameId = undefined;
		if (state.drawn(now as number)) {
			queueMicrotask(schedule);
			return;
		}
		return draw(now as number, true, encoder);
	}
	let needsView = false;
	let compute: GPUComputePassEncoder;
	function stamp(timed: boolean, first?: number, last?: number) {
		return timed && timer
			? { querySet: timer.querySet, beginningOfPassWriteIndex: first, endOfPassWriteIndex: last }
			: undefined;
	}
	function run(pipe: Pipe, group: GPUBindGroup, x = 1, y = 1) {
		compute.setPipeline(pipe.p);
		compute.setBindGroup(0, group);
		compute.dispatchWorkgroups(Math.ceil(x), Math.ceil(y));
	}
	const driver = { kernel: configureBlur };
	function beginOutput(encoder: GPUCommandEncoder, timed: boolean, view: GPUTexture | GPUTextureView) {
		return encoder.beginRenderPass({
			colorAttachments: [{ view, loadOp: "clear", storeOp: "store", clearValue: [0, 0, 0, 1] }],
			timestampWrites: stamp(timed, undefined, 3),
		});
	}
	const state = new GpuBackground(driver, options, render, palette, fullMap);
	const params = state.uniforms();
	if (render) {
		setOpacity(0);
		canvas.style.backgroundColor = "#000";
		configure();
	}
	function draw(now: number, joined = false, sharedCommands?: GPUCommandEncoder) {
		frameId = undefined;
		if (metrics.frames - completed >= 4) {
			metrics.throttled++;
			blocked = true;
			return;
		}
		try {
			if (surface.lost) throw Error("Background device lost");
			if (render && (canvasWidth !== canvas.width || canvasHeight !== canvas.height)) {
				// While the display changes, the output for its new range may still be on its way.
				configure(outputFor(canvasFormat(win, wanted())).p ? wanted() : extended);
			}
			const unread = !!video && (video.readyState < 2 || video.seeking || !video.videoWidth);
			const still = reduced.matches || paused();
			const beatValue = drawing && !still && config.reactive && beat ? beat(now) || 0 : undefined;
			if (video && !video.requestVideoFrameCallback && position !== video.currentTime) state.mark();
			const cached = video && moment !== undefined && matchesLoop(video) ? loop.get(moment) : undefined;
			const plan = state.draw(
				now,
				still,
				reduced.matches,
				typeof beatValue === "object" ? beatValue.speed || 0 : beatValue,
				typeof beatValue === "object" ? beatValue.zoom || 0 : undefined,
				unread,
				!!output?.p,
				extended,
				!!video?.loop,
				published,
				canvas.width,
				canvas.height,
				!!cached,
			);
			function continueAnimation() {
				if (plan & Pass.Again || (video && !paused() && !video.requestVideoFrameCallback)) schedule();
				else watchVideo();
			}
			if (!(plan & (Pass.Capture | Pass.Present | Pass.Publish))) {
				if (joined) queueMicrotask(continueAnimation);
				else continueAnimation();
				return;
			}
			const index = plan & Pass.MapOne ? 1 : 0;
			const capture = !!(plan & Pass.Capture);
			const present = !!(plan & Pass.Present);
			const publish = !!(plan & Pass.Publish);
			let added: number | undefined;
			const timed = !!((present || capture) && timer && timer.result.mapState === "unmapped");
			const taking = video && (capture || publish);
			const importing = taking && !cached;
			let external: GPUExternalTexture | undefined;
			if (importing) {
				const start = performance.now();
				try {
					external = device.importExternalTexture({ source: video!, colorSpace: "srgb" });
				} catch (error) {
					if ((error as DOMException).name !== "OperationError") throw error;
					state.reject();
					if (joined) queueMicrotask(schedule);
					else schedule();
					return;
				} finally {
					metrics.importMs += performance.now() - start;
					metrics.imports++;
				}
			}
			if (plan & Pass.Kernel) state.configure(driver);
			const opacity = plan & Pass.Fading ? state.opacity() : config.opacity;
			// External textures expire at the task boundary. Submit their own
			// command buffer alongside the lyrics. Otherwise share the encoder.
			const own = !!importing || !sharedCommands;
			const encoder = own ? device.createCommandEncoder() : sharedCommands!;
			if (plan & Pass.Reset) encoder.clearBuffer(analysis);
			if (capture || publish) {
				const previous = 1 - index;
				const w = options.width / 8;
				const h = options.height / 8;
				compute = encoder.beginComputePass({ timestampWrites: capture ? stamp(timed, 0, 1) : undefined });
				if (external) {
					const pipe = capture ? videoCapture : videoPick;
					const entries: GPUBindGroupEntry[] = [
						{ binding: SAMPLER, resource: sampler },
						{ binding: PARAMS, resource: { buffer: uniforms } },
						{ binding: FRAME, resource: external },
						{ binding: RAW, resource: raw.view },
					];
					if (capture)
						entries.push(
							{ binding: HISTORY, resource: maps[previous].view },
							{ binding: INTO, resource: maps[index].view },
						);
					run(pipe, device.createBindGroup({ layout: pipe.layout, entries }), w, h);
					added = keep();
				} else if (capture) {
					// Many covers never loop. Build a cached frame's bindings only
					// when it is replayed, and only for the history map it needs.
					if (cached) cached.captures![previous] ??= captureOf(cached.map.view, previous);
					run(artCapture, (cached?.captures ?? artGroups!)[previous], w, h);
				}
				if (taking) position = video!.currentTime;
				if (capture && plan & Pass.Fading) moment = undefined;
				if (plan & Pass.Analyze) {
					run(analyze, cached ? analysisOf(cached) : video ? rawGroup : mapGroups![index]);
					metrics.analyses++;
				}
				compute.end();
			}
			if (publish) {
				encoder.copyBufferToBuffer(analysis, 0, shared, 0, 48);
				metrics.palettes++;
			}
			// Read the current buffer because growing Wasm memory replaces it.
			device.queue.writeBuffer(uniforms, 0, memory.buffer, params, 144);
			if (present) {
				compute = encoder.beginComputePass({ timestampWrites: stamp(timed, 2) });
				run(warp, warpGroup as GPUBindGroup, WARP_GRID / 8, WARP_GRID / 8);
				if (plan & Pass.Blur) {
					for (const { pipe, groups, width, height } of blurred!.steps)
						run(pipe, groups[index % groups.length], width / 8, height / 8);
				}
				compute.end();
				const texture = ctx.getCurrentTexture();
				// Older browsers only accept explicit views as attachments.
				let pass: GPURenderPassEncoder;
				try {
					pass = beginOutput(encoder, timed, needsView ? texture.createView() : texture);
				} catch (error) {
					if (needsView || !(error instanceof TypeError)) throw error;
					needsView = true;
					pass = beginOutput(encoder, timed, texture.createView());
				}
				pass.setPipeline(output!.p!);
				pass.setBindGroup(0, outputGroup);
				pass.draw(3);
				pass.end();
			}
			if (timed && timer) {
				encoder.resolveQuerySet(timer.querySet, 0, 4, timer.resolve, 0);
				encoder.copyBufferToBuffer(timer.resolve, 0, timer.result, 0, 32);
			}
			const buffer = own ? encoder.finish() : undefined;
			const batch: Batch | null = joined ? { buffer, submitted: false } : null;
			if (!batch) device.queue.submit([buffer!]);
			const token = generation;
			function submitted() {
				if (disposed) return;
				// A rejected lyric pass falls back to a separate encoder. Its
				// discarded background must be recaptured before publication.
				if (batch && !batch.submitted) {
					drop(added);
					if (generation === token) {
						state.reject();
						schedule();
					}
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
				if (present && opacity !== visibleOpacity) setOpacity(opacity);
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
		state.free();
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
