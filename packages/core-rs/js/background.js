// Optional browser side of a BackgroundSurface. The build embeds the validated
// WGSL here, outside the lyrics bundle. Palette and brightness stay on the device.
const WARP_GRID = 28;
const shader = "__BACKGROUND_WGSL__";
const clamp = (n, low, high) => Math.max(low, Math.min(high, n));
const cosine = (t) => 0.5 - 0.5 * Math.cos(Math.PI * clamp(t, 0, 1));

// All of Kawarp's blur passes as one matrix for each axis. Pass i samples halfway
// between the texels i and i + 1 to either side of 128, where the edges repeat. The
// more passes, the smoother the rows, and the fewer texels carry the same picture.
function blurKernel(passes) {
	const n = 128;
	const cells = passes < 5 ? n : passes < 8 ? 64 : 32;
	const size = passes < 8 ? n : 64;
	const rows = [];
	const share = new Float32Array(n);
	for (let r = 0; r < size; r++) {
		// With half the outputs, each is the average of two rows.
		let row = new Float32Array(n).fill(size / n, (r * n) / size, ((r + 1) * n) / size);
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
		const sums = new Float32Array(cells);
		row.forEach((w, c) => {
			share[c] += w;
			sums[Math.floor((c * cells) / n)] += w;
		});
		rows.push(sums);
	}
	// Edge samples count more than others in the same cell.
	const step = n / cells;
	for (let c = 0; c < n; c += step) {
		const cell = share.subarray(c, c + step);
		const total = cell.reduce((sum, w) => sum + w);
		cell.forEach((w, i) => {
			cell[i] = w / total;
		});
	}
	const used = (w) => w > 1e-5;
	const spans = rows.map((row) => [row.findIndex(used), row.findLastIndex(used) + 1]);
	const taps = Math.max(...spans.map(([first, end]) => end - first));
	const data = [cells, taps, ...share];
	rows.forEach((row, r) => {
		const first = Math.min(spans[r][0], cells - taps);
		data.push(first, ...row.subarray(first, first + taps));
	});
	return { cells, size, data: new Float32Array(data) };
}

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
	return {
		enabled: config.enabled !== false && (!video || config.videoEnabled !== false),
		brightness: mode("Brightness", number("backgroundBrightness", 0.5, 0, 1), 0, 1),
		opacity: mode("Opacity", 1, 0, 1),
		warp: mode("WarpIntensity", 1, 0, 1),
		passes: Math.floor(mode("BlurPasses", 8, 0, 40)),
		speed: mode("AnimationSpeed", 1, 0, 4),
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
		// The motion is slow and heavily blurred. Painted 30 times a second, no pixel is
		// ever more than 2/255 from its color at 60. 0 paints on every refresh.
		drawRate: number("backgroundFrameRate", 30, 0, Number.MAX_SAFE_INTEGER),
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
	} = {},
) {
	const surface = await acquire(canvas);
	const device = surface.device;
	let background;
	let validation;
	device.pushErrorScope("validation");
	try {
		try {
			background = start(
				surface,
				canvas,
				{ settings, hdr, overrides, palette, render, onError, profile, fullMap },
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
		throw error;
	}
}

function start(
	surface,
	canvas,
	{ settings, hdr, overrides, palette, render, onError, profile, fullMap },
	joinPresentation,
) {
	const device = surface.device;
	const ctx = canvas.getContext("webgpu");
	const win = canvas.ownerDocument.defaultView;
	const high = win.matchMedia("(dynamic-range: high)");
	const reduced = win.matchMedia("(prefers-reduced-motion: reduce)");
	const module = device.createShaderModule({ label: "Braccato background", code: shader });
	const sampler = device.createSampler({ minFilter: "linear", magFilter: "linear" });
	const uniforms = device.createBuffer({ size: 112, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST });
	const data = new Float32Array(28);
	const metrics = {
		imports: 0,
		importMs: 0,
		frames: 0,
		joined: 0,
		presentations: 0,
		throttled: 0,
		analyses: 0,
		palettes: 0,
		mapAnalyses: 0,
		gpuMs: 0,
		ingestMs: 0,
		outputMs: 0,
		timings: 0,
		textureBytes: 0,
	};
	const pipeline = (entryPoint, format = "rgba16float") => {
		const p = device.createRenderPipeline({
			label: `background ${entryPoint}`,
			layout: "auto",
			vertex:
				entryPoint === "output"
					? { module, entryPoint: "warp", constants: { grid: WARP_GRID } }
					: { module, entryPoint: "vertex" },
			primitive: { topology: entryPoint === "output" ? "triangle-strip" : "triangle-list" },
			fragment: { module, entryPoint, targets: entryPoint === "videoShared" ? [{ format }, { format }] : [{ format }] },
		});
		return { p, layout: p.getBindGroupLayout(0) };
	};
	// Keep an unblended map only when both consumers are present. The two
	// attachments share one set of video samples and one draw.
	const options = backgroundSettings(settings, true, overrides);
	// Without smoothing the capture itself is the raw map. No history
	// sample, second attachment, or extra texture is needed.
	const shareVideo = render && palette && options.response > 0;
	const videoPipe = render && pipeline(!options.response ? "direct" : shareVideo ? "videoShared" : "video");
	let artPipe;
	const tintPipe = render && pipeline("tint");
	const blurPipes = render ? [pipeline("across"), pipeline("down")] : [];
	const compute = (entryPoint) =>
		device.createComputePipeline({
			label: `Braccato ${entryPoint}`,
			layout: "auto",
			compute: { module, entryPoint },
		});
	const videoAnalysis = compute("analyzeVideo");
	const mapAnalysis = compute("analyzeMap");
	const views = new Set();
	function texture(width, height, format = "rgba16float", extra = 0) {
		const tex = device.createTexture({
			size: [width, height],
			format,
			usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.TEXTURE_BINDING | extra,
		});
		const bytes = width * height * (format === "rgba16float" ? 8 : 4);
		metrics.textureBytes += bytes;
		const result = {
			view: tex.createView(),
			tex,
			release() {
				tex.destroy();
				views.delete(result);
				metrics.textureBytes -= bytes;
			},
		};
		views.add(result);
		return result;
	}

	const raw = shareVideo ? texture(options.width, options.height) : null;
	const maps = [];
	function allocateMaps() {
		if (!maps.length) maps.push(texture(options.width, options.height), texture(options.width, options.height));
	}
	if (render) allocateMaps();
	const analysis = device.createBuffer({
		label: "Palette and dimming",
		// Three swatches, dimming state, two held accents and scene statistics.
		size: 224,
		usage: GPUBufferUsage.STORAGE | GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_SRC | GPUBufferUsage.COPY_DST,
	});
	const shared = surface.palette;
	const timer =
		profile && device.features.has("timestamp-query")
			? {
					querySet: device.createQuerySet({ type: "timestamp", count: 4 }),
					resolve: device.createBuffer({ size: 32, usage: GPUBufferUsage.QUERY_RESOLVE | GPUBufferUsage.COPY_SRC }),
					result: device.createBuffer({ size: 32, usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ }),
				}
			: null;
	function bind(pipe, src, old, external) {
		const entries = blurPipes.includes(pipe) ? [] : [{ binding: 0, resource: sampler }];
		if (src) entries.push({ binding: 1, resource: src.view });
		const blurs = pipe === tintPipe || blurPipes.includes(pipe);
		if (!blurs) entries.push({ binding: 2, resource: { buffer: uniforms } });
		if (old) entries.push({ binding: 3, resource: old.view });
		if (external) entries.push({ binding: 4, resource: external });
		if (pipe === output) entries.push({ binding: 6, resource: { buffer: analysis } });
		if (blurs) entries.push({ binding: 7, resource: { buffer: blurred.kernel } });
		return device.createBindGroup({ layout: pipe.layout, entries });
	}
	let output;
	let outputGroup;
	// The textures and bindings of the blur. Only another number of passes replaces them.
	let blurred;
	function configureBlur(passes) {
		if (blurred?.passes === passes) return;
		blurred?.release();
		const { cells, size, data } = blurKernel(passes);
		const kernel = device.createBuffer({
			size: data.byteLength,
			usage: GPUBufferUsage.STORAGE | GPUBufferUsage.COPY_DST,
		});
		device.queue.writeBuffer(kernel, 0, data);
		const textures = [texture(cells, cells), texture(size, cells), texture(size, size)];
		blurred = {
			passes,
			kernel,
			textures,
			release() {
				kernel.destroy();
				for (const t of textures) t.release();
			},
		};
		blurred.tint = maps.map((m) => bind(tintPipe, m));
		blurred.groups = blurPipes.map((pipe, i) => bind(pipe, textures[i]));
		if (output) outputGroup = bind(output, textures[2]);
	}
	let extended = false;
	let size = "";
	let source;
	let playback;
	const paused = () => playback && (playback.paused || playback.ended);
	let art;
	let artGroups;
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
	let pendingPresentation = false;
	let imported = Number.NEGATIVE_INFINITY;
	let lastDim = Number.NEGATIVE_INFINITY;
	let lastPalette = Number.NEGATIVE_INFINITY;
	let published = false;
	let drawing = false;
	let resetLight = true;
	let dimUntil = 0;
	let position = -1;
	let clock = 0;
	let fadeStart = 0;
	let faded = 1;
	function resetAnalysis() {
		nextDraw = 0;
		pendingPresentation = false;
		if (published) surface.publishPalette(false);
		published = false;
		resetLight = true;
		dimUntil = 0;
		lastDim = lastPalette = Number.NEGATIVE_INFINITY;
	}
	function configure() {
		// Reconfiguring clears the canvas, even if playback is paused.
		pendingPresentation = drawing && haveMap;
		nextDraw = 0;
		extended = surface.configure(!!hdr && high.matches);
		const format = ctx.getConfiguration()?.format;
		if (!format) throw Error("Missing background canvas configuration");
		output = pipeline("output", format);
		outputGroup = blurred && bind(output, blurred.textures[2]);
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
		configureBlur(options.passes);
		configure();
	}
	function stopFrame() {
		if (frameId !== undefined) win.cancelAnimationFrame(frameId);
		if (videoId !== undefined) source?.cancelVideoFrameCallback(videoId);
		frameId = videoId = undefined;
	}
	function schedule() {
		if (disposed || !source || blocked || canvas.ownerDocument.hidden) return;

		if (frameId === undefined) frameId = win.requestAnimationFrame(draw);
		watchVideo();
	}
	function watchVideo() {
		if (disposed || canvas.ownerDocument.hidden) return;
		if (video && !paused() && videoId === undefined && source.requestVideoFrameCallback) {
			videoId = source.requestVideoFrameCallback(() => {
				videoId = undefined;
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
	function invalidate() {
		generation++;
		imported = Number.NEGATIVE_INFINITY;
		resetAnalysis();
		position = -1;
		dirty = true;
		haveMap = false;
		schedule();
	}
	function visibility() {
		stopFrame();
		last = -1;
		nextDraw = 0;
		if (video && !canvas.ownerDocument.hidden && position !== source.currentTime) dirty = true;
		schedule();
	}
	function display() {
		if (!render) return;
		try {
			configure();
			schedule();
		} catch (error) {
			fail(error);
		}
	}
	function playbackChanged() {
		last = -1;
		nextDraw = 0;
		if (paused()) {
			stopFrame();
			if (!dirty && !pendingPresentation && !dimUntil) return;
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
		art?.release();
		art = artGroups = undefined;
	}
	function changed(e) {
		if (e.type === "seeking" || e.type === "emptied" || e.type === "seeked") invalidate();
		else schedule();
	}
	// Song mode paints a still cover, but its animation follows the player.
	function setSource(next, player = next?.tagName === "VIDEO" ? next : null) {
		if (disposed) return;
		if (next === source) {
			if (next && playback !== player) {
				setPlayback(player);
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
		if (drawing) configureBlur(config.passes);
		resetAnalysis();
		if ((!source || !drawing) && visibleOpacity) setOpacity(0);
		if (!source || (!drawing && !palette)) {
			source = null;
			video = false;
			haveMap = false;
			return;
		}
		setPlayback(player);
		last = -1;
		nextDraw = 0;
		imported = Number.NEGATIVE_INFINITY;
		position = -1;
		dirty = true;
		if (video) {
			haveMap = false;
			for (const event of ["seeking", "seeked", "emptied", "loadeddata"]) source.addEventListener(event, changed);
		} else {
			const width = source.naturalWidth || source.width;
			const height = source.naturalHeight || source.height;
			art = texture(width, height, "rgba8unorm", GPUTextureUsage.COPY_DST);
			device.queue.copyExternalImageToTexture({ source, flipY: true }, { texture: art.tex, colorSpace: "srgb" }, [
				width,
				height,
			]);
			allocateMaps();
			artPipe ??= pipeline("artwork");
			artGroups = maps.map((m) => bind(artPipe, art, m));
			fadeStart = win.performance.now();
			faded = 0;
		}
		schedule();
	}
	function pass(encoder, pipe, group, view, timestampWrites) {
		const attachments = [{ view, loadOp: "clear", storeOp: "store", clearValue: [0, 0, 0, 1] }];
		if (raw && pipe === videoPipe) attachments.push({ ...attachments[0], view: raw.view });
		const p = encoder.beginRenderPass({
			colorAttachments: attachments,
			timestampWrites,
		});
		p.setPipeline(pipe.p);
		p.setBindGroup(0, group);
		if (pipe === output) p.draw(2 * (WARP_GRID + 1), WARP_GRID);
		else p.draw(3);
		p.end();
	}
	function analysisGroup(pipe, input) {
		return device.createBindGroup({
			layout: pipe.getBindGroupLayout(0),
			entries: [
				{ binding: 0, resource: sampler },
				input,
				{ binding: 2, resource: { buffer: uniforms } },
				{ binding: 5, resource: { buffer: analysis } },
			],
		});
	}
	const analysisGroups = new Map();
	function analyze(encoder, external, publish) {
		const pipe = external ? videoAnalysis : mapAnalysis;
		let group;
		if (external) {
			group = analysisGroup(pipe, { binding: 4, resource: external });
		} else {
			const resource = (video && raw ? raw : maps[index]).view;
			group = analysisGroups.get(resource);
			if (!group) {
				group = analysisGroup(pipe, { binding: 1, resource });
				analysisGroups.set(resource, group);
			}
		}
		const pass = encoder.beginComputePass();
		pass.setPipeline(pipe);
		pass.setBindGroup(0, group);
		pass.dispatchWorkgroups(1);
		pass.end();
		metrics.analyses++;
		if (!external) metrics.mapAnalyses++;
		if (publish) {
			encoder.copyBufferToBuffer(analysis, 0, shared, 0, 48);
			metrics.palettes++;
		}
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
			if (render && size !== `${canvas.width}x${canvas.height}`) configure();
			if (video && (source.readyState < 2 || source.seeking || !source.videoWidth)) return;
			const dt = last < 0 ? 0 : clamp(now - last, 0, 100);
			last = now;
			const still = reduced.matches || paused();
			const animate = drawing && !still;
			if (animate) clock += (dt * config.speed) / 1000;
			if (video && !source.requestVideoFrameCallback && position !== source.currentTime) dirty = true;
			// Bound both the warp and captures for this canvas. Lyric colors
			// can still sample a new video frame between presentations.
			const period = config.drawRate ? 1000 / config.drawRate : 0;
			const due = !period || still || !haveMap || now + 0.5 >= nextDraw;
			const motion = animate && config.speed && (config.warp || config.dither);
			// With refreshes to spare, take in the cover on one that doesn't paint. A
			// repaint now makes the next refresh one of those.
			const wait = due && haveMap && motion && dt > 0 && period > 1.5 * dt;
			const fresh = dirty && !wait;
			const elapsed = now - imported;
			// Capture alongside palette analysis, even between display ticks.
			// Keep the filtered map until presentation instead of importing twice.
			const capturePeriod = Math.max(period, video && config.rate ? 1000 / config.rate : 0);
			const capture = fresh && (drawing ? elapsed >= capturePeriod - 1 : palette && !video);
			const age = now - lastPalette;
			const publish = palette && fresh && (video ? !config.mediaRate || age >= 1000 / config.mediaRate - 1 : capture);
			if (video && fresh) dirty = false;
			const present = drawing && due && (capture || (haveMap && (pendingPresentation || motion || dimUntil)));
			function continueAnimation() {
				watchVideo();
				if (
					dirty ||
					pendingPresentation ||
					motion ||
					dimUntil ||
					(video && !paused() && !source.requestVideoFrameCallback)
				)
					schedule();
			}
			if (!capture && !present && !publish) {
				continueAnimation();
				return;
			}
			const timed = (present || capture) && timer && timer.result.mapState === "unmapped";
			const stamp = (i) =>
				timed ? { querySet: timer.querySet, beginningOfPassWriteIndex: i, endOfPassWriteIndex: i + 1 } : undefined;
			let response = 1;
			let external;
			const importing = video && (capture || publish);
			// Keep video imports in their own command buffer, submitted alongside the lyrics.
			const own = importing || !sharedEncoder;
			const encoder = own ? device.createCommandEncoder() : sharedEncoder;
			if (importing) {
				const start = performance.now();
				external = device.importExternalTexture({ source, colorSpace: "srgb" });
				metrics.importMs += performance.now() - start;
				metrics.imports++;
				position = source.currentTime;
				dirty = false;
			}
			if (capture) {
				pendingPresentation = drawing;
				if (video) {
					response = haveMap && config.response ? 1 - Math.exp(-elapsed / config.response) : 1;
					pass(
						encoder,
						videoPipe,
						bind(videoPipe, null, config.response ? maps[index] : null, external),
						maps[1 - index].view,
						stamp(0),
					);
				} else {
					const next =
						drawing && haveMap && config.transition && !still ? cosine((now - fadeStart) / config.transition) : 1;
					response = (next - faded) / Math.max(1 - faded, 1e-8);
					faded = next;
					dirty = faded < 1;
					pass(encoder, artPipe, artGroups[index], maps[1 - index].view, stamp(0));
				}
				index = 1 - index;
				haveMap = true;
				imported = now;
				if (drawing) {
					const { tint, groups, textures } = blurred;
					pass(encoder, tintPipe, tint[index], textures[0].view);
					groups.forEach((group, i) => {
						pass(encoder, blurPipes[i], group, textures[i + 1].view);
					});
				}
			}
			const dim =
				drawing && capture && config.strength > 0 && (now - lastDim >= config.interval - 1 || (!video && !dirty));
			const duration = still ? 0 : config.dimMs;
			if (still) dimUntil = 0;
			if (resetLight) {
				encoder.clearBuffer(analysis);
				resetLight = false;
			}
			// A palette update may arrive between capped background captures.
			// Sample this frame directly then, never a stale or smoothed map.
			if (dim || publish) analyze(encoder, palette && capture ? null : external, publish);
			if (dim) {
				lastDim = now;
				dimUntil = duration ? now + duration : 0;
			}
			const blend = !video || !published || !config.mediaResponse ? 1 : 1 - Math.exp(-age / config.mediaResponse);
			if (publish) lastPalette = now;
			const wide = video && palette && !config.squareGrid;
			const gridWidth = wide ? (fullMap ? options.width : 64) : config.grid;
			const gridHeight = wide ? (fullMap ? options.height : 36) : config.grid;
			const samples = gridWidth * gridHeight;
			data.set([
				clock,
				config.warp,
				config.saturation,
				config.dither * (extended ? config.hdrDither : 1),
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
				Number(video && palette),
				config.brightness,
			]);
			device.queue.writeBuffer(uniforms, 0, data);
			if (present) {
				pendingPresentation = false;
				if (now >= dimUntil) dimUntil = 0;
				pass(encoder, output, outputGroup, ctx.getCurrentTexture().createView(), stamp(2));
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
					if (generation === token) invalidate();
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
				if (present && config.opacity !== visibleOpacity) setOpacity(config.opacity);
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
	high.addEventListener("change", display);
	reduced.addEventListener("change", visibility);
	canvas.ownerDocument.addEventListener("visibilitychange", visibility);
	return { setSource, destroy, metrics, resize: display };
}
