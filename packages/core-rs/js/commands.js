// Record a common frame in one call from Wasm. Rust selects the work, supplies
// the shaders and instance buffers, and acquires and presents the surface.
const over = { srcFactor: "one", dstFactor: "one-minus-src-alpha" };

// Backgrounds record before glow and text so both see the current palette.
// Both are recorded and submitted in the same task (external video textures
// expire at its end). Each surface retains its own RAF when the other sleeps.
let backgrounds;
export function joinPresentation(device, prepare) {
	backgrounds ??= new WeakMap();
	if (backgrounds.has(device)) return;
	backgrounds.set(device, prepare);
	return () => backgrounds.delete(device);
}

function pipeline(device, label, module, format, stride, blend, shader = {}) {
	const attributes = Array.from({ length: stride / 16 }, (_, index) => ({
		format: "float32x4",
		offset: index * 16,
		shaderLocation: index + 1,
	}));
	const buffers = stride ? [{ arrayStride: stride, stepMode: "instance", attributes }] : [];
	return device.createRenderPipeline({
		label,
		layout: "auto",
		vertex: { module, entryPoint: shader.vertex ?? "vs_main", buffers },
		fragment: {
			module,
			entryPoint: shader.fragment ?? "fs_main",
			targets: [{ format, blend: blend && { color: blend, alpha: blend } }],
		},
		primitive: { topology: shader.topology ?? "triangle-strip" },
	});
}

// Pass byte offsets and lengths directly to writeBuffer to avoid making a
// typed array for each upload. Read memory.buffer at the call site because
// growing Wasm memory replaces the buffer. Each write copies synchronously.
export function textPipelines(device, format, source, stride, memory, kind, palette, affine) {
	const module = device.createShaderModule({ code: source });
	// Only a theme that turns or skews letters needs the stage that unpacks the angles.
	const vertex = affine ? "vs_affine" : "vs_main";
	let text;
	if (kind === "panels") {
		text = pipeline(device, "batched panels", module, format, stride, over, { fragment: "fs_panels" });
	} else if (kind === "quads") {
		text = pipeline(device, "batched quads", module, format, stride, over, { vertex });
	} else if (kind === "trails" || format === "rgba16float") {
		text = pipeline(device, `batched ${kind}`, module, format, stride, over, { fragment: "fs_hdr_text" });
	} else {
		text = pipeline(device, "batched text", module, format, stride, over, { vertex: "vs_text", fragment: "fs_text" });
	}
	const filter = { magFilter: "linear", minFilter: "linear" };
	const line = device.createSampler({ ...filter, mipmapFilter: "linear" });
	const blur = device.createSampler(filter);
	return { device, module, vertex, stride, text, line, blur, memory, palette, glows: new Map() };
}

function bind(device, program, ...resources) {
	return device.createBindGroup({
		layout: program.getBindGroupLayout(0),
		entries: resources.map((resource, binding) => ({ binding, resource })),
	});
}

function begin(encoder, view, keep = false) {
	return encoder.beginRenderPass({
		colorAttachments: [{ view, loadOp: keep ? "load" : "clear", storeOp: "store" }],
	});
}

function draw(pass, program, group, buffer, offset, count) {
	pass.setPipeline(program);
	pass.setBindGroup(0, group);
	pass.setVertexBuffer(0, buffer, offset);
	pass.draw(4, count);
}

// The base canvas and the strips have separate uniforms. Their groups
// live with the corresponding page bindings, including across strip moves.
function paintTarget(groups, encoder, texture, globals, offset, count) {
	const { programs, pages, atlas, buffer, targets } = groups;
	const { device, text, line, blur } = programs;
	let target = targets.get(globals);
	if (!target) {
		target = bind(device, text, { buffer: globals }, pages, line, atlas, blur, { buffer: programs.palette });
		targets.set(globals, target);
	}
	// A texture attachment saves a JS view object on each presentation.
	// Older implementations reject it during Web IDL conversion, before
	// recording any commands. Retry on the same encoder, once per device.
	let pass;
	try {
		pass = begin(encoder, programs.needsView ? texture.createView() : texture);
	} catch (error) {
		if (programs.needsView || !(error instanceof TypeError)) throw error;
		programs.needsView = true;
		pass = begin(encoder, texture.createView());
	}
	draw(pass, text, target, buffer, offset, count);
	pass.end();
}

function present(groups, encoder, texture, globals, rest, offset, count, background) {
	paintTarget(groups, encoder, texture, globals, offset, count);
	if (rest) {
		for (let i = 0; i < rest.length; i += 2) {
			paintTarget(groups, encoder, rest[i], rest[i + 1], offset, count);
		}
	}
	const { device } = groups.programs;
	const lyrics = encoder.finish();
	device.queue.submit(background?.buffer ? [background.buffer, lyrics] : [lyrics]);
	if (background) background.submitted = true;
}

export function textBindings(programs, pages, atlas, buffer) {
	return { programs, pages, atlas, buffer, targets: new Map() };
}

// The canvas samples `atlas`. If that isn't where the glows are written, `to`
// is its texture and submitBatch gets the rectangles to copy there.
export function glowBindings(programs, pages, atlas, buffer, code, size, result, from, to) {
	const { device, line, glows } = programs;
	let glow = glows.get(code);
	if (!glow) {
		glow = device.createComputePipeline({
			label: "batched glow",
			layout: "auto",
			compute: { module: device.createShaderModule({ code }), entryPoint: "cs_main" },
		});
		glows.set(code, glow);
	}
	const source = bind(device, glow, { buffer, size }, pages, line, result, { buffer: programs.palette });
	return { ...textBindings(programs, pages, atlas, buffer), glow, source, from, to };
}

function dispatchGlow(groups, encoder, tiles, copies) {
	const { glow, source, from, to } = groups;
	const compute = encoder.beginComputePass();
	compute.setPipeline(glow);
	compute.setBindGroup(0, source);
	compute.dispatchWorkgroups(tiles);
	compute.end();
	for (let i = 0; i < copies?.length; i += 6) {
		encoder.copyTextureToTexture(
			{ texture: from, origin: [copies[i], copies[i + 1]] },
			{ texture: to, origin: [copies[i + 2], copies[i + 3]] },
			[copies[i + 4], copies[i + 5]],
		);
	}
}

export function submitBatch(groups, texture, globals, rest, pointer, length, tiles, copies, count) {
	const { programs, buffer } = groups;
	const { device, stride } = programs;
	// writeBuffer copies the Wasm slice before it returns. The text instances
	// immediately follow the variable-length list of glow sources.
	device.queue.writeBuffer(buffer, 0, groups.programs.memory.buffer, pointer, length);
	const encoder = device.createCommandEncoder();
	const background = backgrounds?.get(device)?.(encoder);
	if (tiles) dispatchGlow(groups, encoder, tiles, copies);
	present(groups, encoder, texture, globals, rest, groups.source ? length - count * stride : 0, count, background);
}

// The single-channel coverage pass uses source alpha to clear stale ink.
// The other three pipelines use the same half-float atlas as the wgpu path.
function maskPipelines(programs, glyphCode, blurCode, region) {
	const { device, module, vertex, stride } = programs;
	const glyphs = device.createShaderModule({ code: glyphCode });
	const effects = device.createShaderModule({ code: blurCode });
	const add = { srcFactor: "one", dstFactor: "src-alpha" };
	const masks = pipeline(device, "glyph masks", glyphs, "r8unorm", 0, add);
	const compose = pipeline(device, "quads into the atlas", module, "rgba16float", stride, over, { vertex });
	const clear = pipeline(device, "clear blur regions", effects, "rgba16float", region, undefined, {
		fragment: "fs_clear",
	});
	const filter = pipeline(device, "blur", effects, "rgba16float", region);
	return { masks, compose, clear, filter, region };
}

export function maskBindings(
	programs,
	pages,
	buffer,
	edges,
	atlas,
	scratch,
	globals,
	empty,
	layers,
	pageTexture,
	pageCode,
	glyphCode,
	blurCode,
	region,
) {
	const { device, line, blur } = programs;
	programs.effects ??= maskPipelines(programs, glyphCode, blurCode, region);
	const { masks, compose, clear, filter } = programs.effects;
	const viewport = { buffer: globals };
	const coverage = bind(device, masks, { buffer: edges });
	const jobs = bind(device, compose, viewport, pages, line, empty, blur, { buffer: programs.palette });
	const wipe = bind(device, clear, viewport);
	const across = bind(device, filter, viewport, atlas, blur);
	const down = bind(device, filter, viewport, scratch, blur);
	return {
		...textBindings(programs, pages, atlas, buffer),
		edges,
		scratch,
		coverage,
		jobs,
		wipe,
		across,
		down,
		layers,
		pageTexture,
		pageCode,
		finer: [],
	};
}

// After the layer/start/count triples, each mip update carries its
// level, layer and scissor rectangle. Adjacent draws share one pass.
function downsample(groups, encoder, ranges, start) {
	let i = start;
	const { programs, layers, pageTexture, pageCode, finer } = groups;
	const { device } = programs;
	programs.reducer ??= pipeline(
		device,
		"batched line mips",
		device.createShaderModule({ code: pageCode }),
		"r8unorm",
		0,
		undefined,
		{ fragment: "fs_downsample", topology: "triangle-list" },
	);
	const reducer = programs.reducer;
	while (i < ranges.length) {
		const level = ranges[i];
		const layer = ranges[i + 1];
		finer[level] ??= bind(
			device,
			reducer,
			pageTexture.createView({
				dimension: "2d-array",
				baseMipLevel: level - 1,
				mipLevelCount: 1,
			}),
		);
		const pass = begin(encoder, layers[layer][level], true);
		pass.setPipeline(reducer);
		pass.setBindGroup(0, finer[level]);
		do {
			pass.setScissorRect(ranges[i + 2], ranges[i + 3], ranges[i + 4], ranges[i + 5]);
			pass.draw(3, 1, 0, layer);
			i += 6;
		} while (i < ranges.length && ranges[i] === level && ranges[i + 1] === layer);
		pass.end();
	}
}

export function submitMasks(
	groups,
	texture,
	globals,
	rest,
	pointer,
	length,
	edgesPtr,
	edgesLength,
	offset,
	ranges,
	lineCount,
	glow,
	tiles,
	copies,
	count,
	sources,
	dirty,
	partial,
) {
	const { programs, buffer, edges, atlas, scratch, coverage, jobs, wipe, across, down } = groups;
	const { device, stride, effects } = programs;
	const { masks, compose, clear, filter, region } = effects;
	device.queue.writeBuffer(buffer, 0, groups.programs.memory.buffer, pointer, length);
	if (lineCount) device.queue.writeBuffer(edges, offset, programs.memory.buffer, edgesPtr, edgesLength);
	const encoder = device.createCommandEncoder();
	const background = backgrounds?.get(device)?.(encoder);
	// Preserve draw order when updates cross page boundaries.
	for (let i = 0; i < lineCount * 3; ) {
		const layer = ranges[i];
		const page = begin(encoder, groups.layers[layer][0], true);
		page.setPipeline(masks);
		page.setBindGroup(0, coverage);
		do {
			page.draw(4, ranges[i + 2], 0, ranges[i + 1]);
			i += 3;
		} while (i < lineCount * 3 && ranges[i] === layer);
		page.end();
	}

	if (ranges.length > lineCount * 3) downsample(groups, encoder, ranges, lineCount * 3);
	if (glow) {
		if (tiles) dispatchGlow(glow, encoder, tiles, copies);
		present(glow, encoder, texture, globals, rest, length - count * stride, count, background);
		return;
	}
	if (!dirty) {
		present(groups, encoder, texture, globals, rest, 0, count, background);
		return;
	}
	// The upload packs text, blur sources, horizontal and vertical regions
	// in order. Partial redraws retain the other regions on both writes.
	const horizontal = (count + sources) * stride;
	const vertical = horizontal + dirty * region;
	const source = begin(encoder, atlas, partial);
	if (partial) draw(source, clear, wipe, buffer, vertical, dirty);
	draw(source, compose, jobs, buffer, count * stride, sources);
	source.end();
	const first = begin(encoder, scratch);
	draw(first, filter, across, buffer, horizontal, dirty);
	first.end();
	const second = begin(encoder, atlas, partial);
	draw(second, filter, down, buffer, vertical, dirty);
	second.end();
	present(groups, encoder, texture, globals, rest, 0, count, background);
}
