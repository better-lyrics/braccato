// Record a common frame in one call from Wasm. Rust selects the work, supplies
// the shaders and instance buffers, and acquires and presents the surface.
const over = { srcFactor: "one", dstFactor: "one-minus-src-alpha" };

function pipeline(device, label, module, format, stride, blend, vertex = "vs_main", fragment = "fs_main") {
	const attributes = Array.from({ length: stride / 16 }, (_, index) => ({
		format: "float32x4",
		offset: index * 16,
		shaderLocation: index + 1,
	}));
	const buffers = stride ? [{ arrayStride: stride, stepMode: "instance", attributes }] : [];
	return device.createRenderPipeline({
		label,
		layout: "auto",
		vertex: { module, entryPoint: vertex, buffers },
		fragment: { module, entryPoint: fragment, targets: [{ format, blend: blend && { color: blend, alpha: blend } }] },
		primitive: { topology: "triangle-strip" },
	});
}

// Pass byte offsets and lengths directly to writeBuffer to avoid making a
// typed array for each upload. Read memory.buffer at the call site because
// growing Wasm memory replaces the buffer. Each write copies synchronously.
export function textPipelines(device, format, source, stride, memory, kind = "text") {
	const module = device.createShaderModule({ code: source });
	let text;
	if (kind === "panels") {
		text = pipeline(device, "batched panels", module, format, stride, over, "vs_main", "fs_panels");
	} else if (kind === "quads") {
		text = pipeline(device, "batched quads", module, format, stride, over);
	} else if (format === "rgba16float") {
		text = pipeline(device, "batched text", module, format, stride, over, "vs_main", "fs_hdr_text");
	} else {
		text = pipeline(device, "batched text", module, format, stride, over, "vs_text", "fs_text");
	}
	const filter = { magFilter: "linear", minFilter: "linear" };
	const line = device.createSampler({ ...filter, mipmapFilter: "linear" });
	const blur = device.createSampler(filter);
	return { device, module, stride, text, line, blur, memory };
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

// The base canvas and the moving rows have separate uniforms. Their groups
// live with the corresponding page bindings, including across band changes.
function present(groups, encoder, texture, globals, offset, count) {
	const { programs, pages, atlas, buffer, targets } = groups;
	const { device, text, line, blur } = programs;
	let target = targets.get(globals);
	if (!target) {
		target = bind(device, text, { buffer: globals }, pages, line, atlas, blur);
		targets.set(globals, target);
	}
	// A texture attachment saves a JS view object on each presentation.
	// Older implementations reject it during Web IDL conversion, before
	// recording any commands. Retry on the same encoder, once per device.
	let pass;
	if (programs.needsView) {
		pass = begin(encoder, texture.createView());
	} else {
		try {
			pass = begin(encoder, texture);
		} catch (error) {
			if (!(error instanceof TypeError)) throw error;
			programs.needsView = true;
			pass = begin(encoder, texture.createView());
		}
	}
	draw(pass, text, target, buffer, offset, count);
	pass.end();
	device.queue.submit([encoder.finish()]);
}

export function textBindings(programs, pages, atlas, buffer) {
	return { programs, pages, atlas, buffer, targets: new Map() };
}

export function submitText(groups, texture, globals, pointer, length, count) {
	const { device } = groups.programs;
	device.queue.writeBuffer(groups.buffer, 0, groups.programs.memory.buffer, pointer, length);
	present(groups, device.createCommandEncoder(), texture, globals, 0, count);
}

export function glowBindings(programs, pages, atlas, buffer, code, size) {
	const { device, line } = programs;
	programs.glow ??= device.createComputePipeline({
		label: "batched glow",
		layout: "auto",
		compute: { module: device.createShaderModule({ code }), entryPoint: "cs_main" },
	});
	const source = bind(device, programs.glow, { buffer, size }, pages, line, atlas);
	return { programs, pages, atlas, buffer, source, targets: new Map() };
}

function dispatchGlow(groups, encoder, tiles) {
	const {
		programs: { glow },
		source,
	} = groups;
	const compute = encoder.beginComputePass();
	compute.setPipeline(glow);
	compute.setBindGroup(0, source);
	compute.dispatchWorkgroups(tiles);
	compute.end();
}

export function submitGlow(groups, texture, globals, pointer, length, tiles, count) {
	const { programs, buffer } = groups;
	const { device, stride } = programs;
	// writeBuffer copies the Wasm slice before it returns. The text instances
	// immediately follow the variable-length list of glow sources.
	device.queue.writeBuffer(buffer, 0, groups.programs.memory.buffer, pointer, length);
	const encoder = device.createCommandEncoder();
	dispatchGlow(groups, encoder, tiles);
	present(groups, encoder, texture, globals, length - count * stride, count);
}

// The single-channel coverage pass uses source alpha to clear stale ink.
// The other three pipelines use the same half-float atlas as the wgpu path.
function maskPipelines(programs, glyphCode, blurCode, region) {
	const { device, module, stride } = programs;
	const glyphs = device.createShaderModule({ code: glyphCode });
	const effects = device.createShaderModule({ code: blurCode });
	const add = { srcFactor: "one", dstFactor: "src-alpha" };
	const masks = pipeline(device, "glyph masks", glyphs, "r8unorm", 0, add);
	const compose = pipeline(device, "quads into the atlas", module, "rgba16float", stride, over);
	const clear = pipeline(
		device,
		"clear blur regions",
		effects,
		"rgba16float",
		region,
		undefined,
		"vs_main",
		"fs_clear",
	);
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
	const jobs = bind(device, compose, viewport, pages, line, empty, blur);
	const wipe = bind(device, clear, viewport);
	const across = bind(device, filter, viewport, atlas, blur);
	const down = bind(device, filter, viewport, scratch, blur);
	return {
		programs,
		pages,
		buffer,
		edges,
		atlas,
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
		targets: new Map(),
	};
}

// After the layer/start/count triples, each mip update carries its
// level, layer and scissor rectangle. Adjacent draws share one pass.
function downsample(groups, encoder, ranges, start) {
	let i = start;
	const { programs, layers, pageTexture, pageCode, finer } = groups;
	const { device } = programs;
	if (!programs.reducer) {
		const module = device.createShaderModule({ code: pageCode });
		programs.reducer = device.createRenderPipeline({
			label: "batched line mips",
			layout: "auto",
			vertex: { module, entryPoint: "vs_main" },
			fragment: { module, entryPoint: "fs_downsample", targets: [{ format: "r8unorm" }] },
		});
	}
	const pipeline = programs.reducer;
	while (i < ranges.length) {
		const level = ranges[i];
		const layer = ranges[i + 1];
		finer[level] ??= bind(
			device,
			pipeline,
			pageTexture.createView({
				dimension: "2d-array",
				baseMipLevel: level - 1,
				mipLevelCount: 1,
			}),
		);
		const pass = begin(encoder, layers[layer][level], true);
		pass.setPipeline(pipeline);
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
	pointer,
	length,
	edgesPtr,
	edgesLength,
	offset,
	ranges,
	lineCount,
	glow,
	tiles,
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
		if (tiles) dispatchGlow(glow, encoder, tiles);
		present(glow, encoder, texture, globals, length - count * stride, count);
		return;
	}
	if (!dirty) {
		present(groups, encoder, texture, globals, 0, count);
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
	present(groups, encoder, texture, globals, 0, count);
}
