// Optional browser side of a BackgroundSurface. The build embeds the validated
// WGSL here, outside the lyrics bundle. Palette and brightness stay on the device.
const shader = "__BACKGROUND_WGSL__";
const clamp = (n, low, high) => Math.max(low, Math.min(high, n));
const cosine = (t) => 0.5 - 0.5 * Math.cos(Math.PI * clamp(t, 0, 1));

// Accept the flat Shaders export and a versioned envelope. Never copy arbitrary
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
		opacity: mode("Opacity", video ? 1 : 0.75, 0, 1),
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
	const uniforms = device.createBuffer({ size: 96, usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST });
	const data = new Float32Array(24);
	const metrics = {
		imports: 0,
		importMs: 0,
		frames: 0,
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
			vertex: { module, entryPoint: "vertex" },
			fragment: { module, entryPoint, targets: entryPoint === "videoShared" ? [{ format }, { format }] : [{ format }] },
		});
		return { p, layout: p.getBindGroupLayout(0) };
	};
	// Keep an unblended map only when both consumers are present. The two
	// attachments share one set of video samples and one draw.
	const shareVideo = render && palette;
	const videoPipe = render && pipeline(shareVideo ? "videoShared" : "video");
	let artPipe;
	const tintPipe = render && pipeline("tint");
	const blurPipe = render && pipeline("blur");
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
	const options = backgroundSettings(settings, true, overrides);
	const raw = shareVideo ? texture(options.width, options.height) : null;
	const maps = [];
	function allocateMaps() {
		if (!maps.length) maps.push(texture(options.width, options.height), texture(options.width, options.height));
	}
	if (render) allocateMaps();
	const blurred = render ? [texture(128, 128), texture(128, 128)] : [];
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
		const entries = [{ binding: 0, resource: sampler }];
		if (src) entries.push({ binding: 1, resource: src.view });
		if (pipe !== blurPipe && pipe !== tintPipe) entries.push({ binding: 2, resource: { buffer: uniforms } });
		if (old) entries.push({ binding: 3, resource: old.view });
		if (external) entries.push({ binding: 4, resource: external });
		if (pipe === output) entries.push({ binding: 6, resource: { buffer: analysis } });
		return device.createBindGroup({ layout: pipe.layout, entries });
	}
	let output;
	const tintGroups = render ? maps.map((m) => bind(tintPipe, m)) : [];

	const blurGroups = blurred.map((m) => bind(blurPipe, m));
	let outputGroups;
	let extended = false;
	let size = "";
	let source;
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
		if (published) surface.publishPalette(false);
		published = false;
		resetLight = true;
		dimUntil = 0;
		lastDim = lastPalette = Number.NEGATIVE_INFINITY;
	}
	function configure() {
		extended = surface.configure(!!hdr && high.matches);
		const format = ctx.getConfiguration()?.format;
		if (!format) throw Error("Missing background canvas configuration");
		output = pipeline("output", format);
		outputGroups = blurred.map((m) => bind(output, m));
		size = `${canvas.width}x${canvas.height}`;
		canvas.dataset.range = extended ? "hdr" : "sdr";
	}
	if (render) configure();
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
		if (video && videoId === undefined && source.requestVideoFrameCallback) {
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
	function detach() {
		stopFrame();
		if (video)
			for (const event of ["seeking", "seeked", "emptied", "loadeddata", "play", "pause"])
				source.removeEventListener(event, changed);
		art?.release();
		art = artGroups = undefined;
	}
	function changed(e) {
		if (e.type === "seeking" || e.type === "emptied" || e.type === "seeked") invalidate();
		else schedule();
	}
	function setSource(next) {
		if (disposed || next === source) return;
		detach();
		generation++;
		source = next;
		video = source?.tagName === "VIDEO";
		config = backgroundSettings(settings, video, overrides);
		drawing = render && config.enabled;
		resetAnalysis();
		canvas.style.opacity = source && drawing ? String(config.opacity) : "0";
		if (!source || (!drawing && !palette)) {
			source = null;
			video = false;
			haveMap = false;
			return;
		}
		last = -1;
		imported = Number.NEGATIVE_INFINITY;
		position = -1;
		dirty = true;
		if (video) {
			haveMap = false;
			for (const event of ["seeking", "seeked", "emptied", "loadeddata", "play", "pause"])
				source.addEventListener(event, changed);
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
	function pass(encoder, pipe, group, view, offset, timestampWrites) {
		const attachments = [{ view, loadOp: "clear", storeOp: "store", clearValue: [0, 0, 0, 1] }];
		if (raw && pipe === videoPipe) attachments.push({ ...attachments[0], view: raw.view });
		const p = encoder.beginRenderPass({
			colorAttachments: attachments,
			timestampWrites,
		});
		p.setPipeline(pipe.p);
		p.setBindGroup(0, group);
		p.draw(3, 1, 0, offset);
		p.end();
	}
	function analyze(encoder, external, publish) {
		const pipe = external ? videoAnalysis : mapAnalysis;
		const group = device.createBindGroup({
			layout: pipe.getBindGroupLayout(0),
			entries: [
				{ binding: 0, resource: sampler },
				external ? { binding: 4, resource: external } : { binding: 1, resource: video ? raw.view : maps[index].view },
				{ binding: 2, resource: { buffer: uniforms } },
				{ binding: 5, resource: { buffer: analysis } },
			],
		});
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

	async function record() {
		await timer.result.mapAsync(GPUMapMode.READ);
		const t = new BigUint64Array(timer.result.getMappedRange());
		metrics.ingestMs += Number(t[1] - t[0]) / 1e6;
		metrics.outputMs += Number(t[3] - t[2]) / 1e6;
		metrics.gpuMs += Number(t[3] - t[0]) / 1e6;
		metrics.timings++;
		timer.result.unmap();
	}
	// The lyric pass can arrive on either side of our RAF. If we drew
	// first, move the next callback behind the lyric callback. If the
	// lyrics stop, that callback continues rendering independently.
	function prepare() {
		if (frameId === undefined || disposed || canvas.ownerDocument.hidden) return;
		const now = canvas.ownerDocument.timeline.currentTime;
		if (now == null) return;
		win.cancelAnimationFrame(frameId);
		frameId = undefined;
		if (now <= last) {
			queueMicrotask(schedule);
			return;
		}
		return draw(now, true);
	}
	function draw(now, joined = false) {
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
			const animate = drawing && !reduced.matches && (!video || !source.paused);
			if (animate) clock += (dt * config.speed) / 1000;
			if (video && !source.requestVideoFrameCallback && position !== source.currentTime) dirty = true;
			const elapsed = now - imported;
			const capture =
				(drawing || (!video && palette)) && dirty && (!video || !config.rate || elapsed >= 1000 / config.rate - 1);
			const age = now - lastPalette;
			const publish = palette && dirty && (!video || !config.mediaRate || age >= 1000 / config.mediaRate - 1);
			// Drop skipped frames. The next decoded frame wakes us even for a static background.
			if (video && source.requestVideoFrameCallback) dirty = false;
			if (!capture && !publish && (!drawing || !haveMap || (!(animate && config.speed) && !dimUntil))) {
				watchVideo();
				if (video && !source.requestVideoFrameCallback && !source.paused) schedule();
				return;
			}
			const timed = drawing && capture && timer && timer.result.mapState === "unmapped";
			const stamp = (i) =>
				timed ? { querySet: timer.querySet, beginningOfPassWriteIndex: i, endOfPassWriteIndex: i + 1 } : undefined;
			const encoder = device.createCommandEncoder();
			let response = 1;
			let external;
			if (video && (capture || publish)) {
				const start = performance.now();
				external = device.importExternalTexture({ source, colorSpace: "srgb" });
				metrics.importMs += performance.now() - start;
				metrics.imports++;
				position = source.currentTime;
				dirty = false;
			}
			if (capture) {
				if (video) {
					response = haveMap && config.response ? 1 - Math.exp(-elapsed / config.response) : 1;
					pass(encoder, videoPipe, bind(videoPipe, null, maps[index], external), maps[1 - index].view, 0, stamp(0));
				} else {
					const next =
						drawing && haveMap && config.transition && !reduced.matches
							? cosine((now - fadeStart) / config.transition)
							: 1;
					response = (next - faded) / Math.max(1 - faded, 1e-8);
					faded = next;
					dirty = faded < 1;
					pass(encoder, artPipe, artGroups[index], maps[1 - index].view, 0, stamp(0));
				}
				index = 1 - index;
				haveMap = true;
				imported = now;
				if (drawing) {
					pass(encoder, tintPipe, tintGroups[index], blurred[0].view);
					for (let i = 0; i < config.passes; i++)
						pass(encoder, blurPipe, blurGroups[i % 2], blurred[1 - (i % 2)].view, i);
				}
			}
			const dim =
				drawing && capture && config.strength > 0 && (now - lastDim >= config.interval - 1 || (!video && !dirty));
			const duration = reduced.matches ? 0 : config.dimMs;
			if (resetLight) {
				encoder.clearBuffer(analysis);
				resetLight = false;
			}
			// A palette update may arrive between capped background captures.
			// Sample this frame directly then, never a stale or smoothed map.
			if (dim || publish) analyze(encoder, raw && capture ? null : external, publish);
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
			]);
			device.queue.writeBuffer(uniforms, 0, data);
			if (now >= dimUntil) dimUntil = 0;
			if (drawing && haveMap)
				pass(encoder, output, outputGroups[config.passes % 2], ctx.getCurrentTexture().createView(), 0, stamp(2));
			if (timed) {
				encoder.resolveQuerySet(timer.querySet, 0, 4, timer.resolve, 0);
				encoder.copyBufferToBuffer(timer.resolve, 0, timer.result, 0, 32);
			}
			const buffer = encoder.finish();
			if (!joined) device.queue.submit([buffer]);
			const serial = ++metrics.frames;
			const token = generation;
			function submitted() {
				if (disposed) return;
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
				if (timed) record().catch(fail);
				if (generation !== token || !source) return;
				watchVideo();
				if (
					dirty ||
					(animate && config.speed) ||
					now < dimUntil ||
					(video && !source.paused && !source.requestVideoFrameCallback)
				)
					schedule();
			}
			// Publish only once the combined submission has reached the queue.
			if (joined) queueMicrotask(submitted);
			else submitted();
			return buffer;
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
		uniforms.destroy();
		resetAnalysis();
		analysis.destroy();
		timer?.querySet.destroy();
		timer?.resolve.destroy();
		timer?.result.destroy();
		if (render) ctx.unconfigure();
		surface.free();
	}
	const leave = joinPresentation?.(device, prepare);
	watchLoss(device, fail);
	high.addEventListener("change", display);
	reduced.addEventListener("change", visibility);
	canvas.ownerDocument.addEventListener("visibilitychange", visibility);
	return { setSource, destroy, metrics, resize: display };
}
