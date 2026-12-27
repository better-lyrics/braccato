// Record a common frame in one call from Wasm. Rust selects the work, supplies
// the instance buffers, and acquires and presents the surface.
import { canvasPipeline } from "./pipelines.js";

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
export function glowBindings(programs, pages, atlas, buffer, plain, size, result, from, to) {
	const { device, line } = programs;
	const glow = programs.glow[Number(plain)];
	const source = bind(device, glow, { buffer, size }, pages, line, result, { buffer: programs.palette });
	return { ...textBindings(programs, pages, atlas, buffer), glow, source, from, to };
}

function dispatchGlow(groups, encoder, tiles, copyPtr, copyLen) {
	const { glow, source, from, to } = groups;
	const compute = encoder.beginComputePass();
	compute.setPipeline(glow);
	compute.setBindGroup(0, source);
	compute.dispatchWorkgroups(tiles);
	compute.end();
	if (!copyLen) return;
	const copies = new Uint32Array(groups.programs.memory.buffer, copyPtr, copyLen);
	for (let i = 0; i < copies.length; i += 6) {
		encoder.copyTextureToTexture(
			{ texture: from, origin: [copies[i], copies[i + 1]] },
			{ texture: to, origin: [copies[i + 2], copies[i + 3]] },
			[copies[i + 4], copies[i + 5]],
		);
	}
}

export function submitBatch(
	groups,
	kind,
	hdr,
	texture,
	globals,
	rest,
	pointer,
	length,
	tiles,
	copyPtr,
	copyLen,
	count,
) {
	const { programs, buffer } = groups;
	const { device, stride } = programs;
	programs.text = canvasPipeline(programs, kind, hdr);
	// Pass byte offsets and lengths directly to writeBuffer to avoid making a
	// typed array for each upload. Read memory.buffer at the call site because
	// growing Wasm memory replaces the buffer.
	// writeBuffer copies the Wasm slice before it returns. The text instances
	// immediately follow the variable-length list of glow sources.
	device.queue.writeBuffer(buffer, 0, groups.programs.memory.buffer, pointer, length);
	const encoder = device.createCommandEncoder();
	const background = backgrounds?.get(device)?.(encoder);
	if (tiles) dispatchGlow(groups, encoder, tiles, copyPtr, copyLen);
	present(groups, encoder, texture, globals, rest, groups.source ? length - count * stride : 0, count, background);
}

export function maskBindings(programs, pages, buffer, edges, atlas, scratch, globals, empty, layers, pageTexture) {
	const { device, line, blur, compose, filter } = programs;
	const { masks, reducer } = programs.pages[pageTexture.format];
	const viewport = { buffer: globals };
	const coverage = bind(device, masks, { buffer: edges });
	const jobs = bind(device, compose, viewport, pages, line, empty, blur, { buffer: programs.palette });
	const across = bind(device, filter, viewport, atlas, blur);
	const down = bind(device, filter, viewport, scratch, blur);
	return {
		...textBindings(programs, pages, atlas, buffer),
		edges,
		scratch,
		coverage,
		jobs,
		across,
		down,
		layers,
		pageTexture,
		masks,
		reducer,
		finer: [],
	};
}

// After the layer/start/count triples, each mip update carries its
// level, layer and scissor rectangle. Adjacent draws share one pass.
function downsample(groups, encoder, ranges, start) {
	let i = start;
	const { programs, layers, pageTexture, reducer, finer } = groups;
	const { device } = programs;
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
	kind,
	hdr,
	texture,
	globals,
	rest,
	pointer,
	length,
	edgesPtr,
	edgesLength,
	rangePtr,
	rangeLen,
	lineCount,
	glow,
	tiles,
	copyPtr,
	copyLen,
	count,
	sources,
	dirty,
	partial,
) {
	const { programs, buffer, edges, atlas, scratch, masks, coverage, jobs, across, down } = groups;
	const { device, stride, region, compose, clear, filter } = programs;
	programs.text = canvasPipeline(programs, kind, hdr);
	device.queue.writeBuffer(buffer, 0, groups.programs.memory.buffer, pointer, length);
	if (lineCount) device.queue.writeBuffer(edges, 0, programs.memory.buffer, edgesPtr, edgesLength);
	const encoder = device.createCommandEncoder();
	const background = backgrounds?.get(device)?.(encoder);
	// Recording a background can grow Wasm memory and detach its old buffer.
	// Make the range and glow views only when the commands need them.
	const ranges = rangeLen ? new Uint32Array(programs.memory.buffer, rangePtr, rangeLen) : null;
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

	if (rangeLen > lineCount * 3) downsample(groups, encoder, ranges, lineCount * 3);
	if (glow) {
		if (tiles) dispatchGlow(glow, encoder, tiles, copyPtr, copyLen);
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
	if (partial) draw(source, clear, down, buffer, vertical, dirty);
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
