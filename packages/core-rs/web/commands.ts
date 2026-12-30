// Record a common frame in one call from Wasm. Rust selects the work, supplies
// the instance buffers, and acquires and presents the surface.
import { type Programs, canvasPipeline } from "./pipelines.js";

type TextBindings = ReturnType<typeof textBindings>;
type GlowBindings = ReturnType<typeof glowBindings>;
type MaskBindings = ReturnType<typeof maskBindings>;
// commands.rs supplies alternating texture and uniform buffer pairs for strips.
type Strips = (GPUTexture | GPUBuffer)[] | undefined;
type Background = { buffer?: GPUCommandBuffer; submitted: boolean } | null | undefined;
type Prepare = (encoder: GPUCommandEncoder) => Background;

// Sample the two clocks on entry to the frame. The animation timestamp can
// precede the callback by several milliseconds, so it cannot time CPU work.
export function frameCallback(win: Window, run: (now: number, started: number, wallMs: number) => void) {
	const perf = win.performance;
	return (now: number) => run(now, perf.now(), Date.now());
}

// Backgrounds record before glow and text so both see the current palette.
// Both are recorded and submitted in the same task (external video textures
// expire at its end). Each surface retains its own RAF when the other sleeps.
let backgrounds: WeakMap<GPUDevice, Prepare> | undefined;
export function joinPresentation(device: GPUDevice, prepare: Prepare) {
	backgrounds ??= new WeakMap();
	if (backgrounds.has(device)) return;
	backgrounds.set(device, prepare);
	return () => backgrounds!.delete(device);
}

function bind(device: GPUDevice, program: GPURenderPipeline | GPUComputePipeline, ...resources: GPUBindingResource[]) {
	return device.createBindGroup({
		layout: program.getBindGroupLayout(0),
		entries: resources.map((resource, binding) => ({ binding, resource })),
	});
}

function begin(encoder: GPUCommandEncoder, view: GPUTexture | GPUTextureView, keep = false) {
	return encoder.beginRenderPass({
		colorAttachments: [{ view, loadOp: keep ? "load" : "clear", storeOp: "store" }],
	});
}

function draw(
	pass: GPURenderPassEncoder,
	program: GPURenderPipeline,
	group: GPUBindGroup,
	buffer: GPUBuffer,
	offset: number,
	count: number,
) {
	pass.setPipeline(program);
	pass.setBindGroup(0, group);
	pass.setVertexBuffer(0, buffer, offset);
	pass.draw(4, count);
}

// The base canvas and the strips have separate uniforms. Their groups
// live with the corresponding page bindings, including across strip moves.
function paintTarget(
	groups: TextBindings,
	encoder: GPUCommandEncoder,
	texture: GPUTexture,
	globals: GPUBuffer,
	offset: number,
	count: number,
) {
	const { programs, pages, atlas, buffer, targets } = groups;
	const { device, text, line, blur } = programs;
	let target = targets.get(globals);
	if (!target) {
		target = bind(device, text!, { buffer: globals }, pages, line, atlas, blur, { buffer: programs.palette });
		targets.set(globals, target);
	}
	// A texture attachment saves a JS view object on each presentation.
	// Older implementations reject it during Web IDL conversion, before
	// recording any commands. Retry on the same encoder, once per device.
	let pass: GPURenderPassEncoder;
	try {
		pass = begin(encoder, programs.needsView ? texture.createView() : texture);
	} catch (error) {
		if (programs.needsView || !(error instanceof TypeError)) throw error;
		programs.needsView = true;
		pass = begin(encoder, texture.createView());
	}
	draw(pass, text!, target, buffer, offset, count);
	pass.end();
}

function present(
	groups: TextBindings,
	encoder: GPUCommandEncoder,
	texture: GPUTexture,
	globals: GPUBuffer,
	rest: Strips,
	offset: number,
	count: number,
	background: Background,
) {
	paintTarget(groups, encoder, texture, globals, offset, count);
	if (rest) {
		for (let i = 0; i < rest.length; i += 2) {
			paintTarget(groups, encoder, rest[i] as GPUTexture, rest[i + 1] as GPUBuffer, offset, count);
		}
	}
	const { device } = groups.programs;
	const lyrics = encoder.finish();
	device.queue.submit(background?.buffer ? [background.buffer, lyrics] : [lyrics]);
	if (background) background.submitted = true;
}

export function textBindings(programs: Programs, pages: GPUTextureView, atlas: GPUTextureView, buffer: GPUBuffer) {
	return { programs, pages, atlas, buffer, targets: new Map<GPUBuffer, GPUBindGroup>() };
}

// The canvas samples `atlas`. If that isn't where the glows are written, `to`
// is its texture and submitBatch gets the rectangles to copy there.
export function glowBindings(
	programs: Programs,
	pages: GPUTextureView,
	atlas: GPUTextureView,
	buffer: GPUBuffer,
	plain: boolean,
	size: number,
	result: GPUTextureView,
	from: GPUTexture,
	to?: GPUTexture,
) {
	const { device, line } = programs;
	const glow = programs.glow[Number(plain)]!;
	const source = bind(device, glow, { buffer, size }, pages, line, result, { buffer: programs.palette });
	return { ...textBindings(programs, pages, atlas, buffer), glow, source, from, to };
}

function dispatchGlow(groups: GlowBindings, encoder: GPUCommandEncoder, tiles: number, copies?: Uint32Array) {
	const { glow, source, from, to } = groups;
	const compute = encoder.beginComputePass();
	compute.setPipeline(glow);
	compute.setBindGroup(0, source);
	compute.dispatchWorkgroups(tiles);
	compute.end();
	if (!copies) return;
	for (let i = 0; i < copies.length; i += 6) {
		encoder.copyTextureToTexture(
			{ texture: from, origin: [copies[i], copies[i + 1]] },
			{ texture: to!, origin: [copies[i + 2], copies[i + 3]] },
			[copies[i + 4], copies[i + 5]],
		);
	}
}

export function submitBatch(
	groups: (TextBindings & { source?: never }) | GlowBindings,
	kind: number,
	hdr: boolean,
	texture: GPUTexture,
	globals: GPUBuffer,
	rest: Strips,
	pointer: number,
	length: number,
	tiles: number,
	copies: Uint32Array | undefined,
	count: number,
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
	if (tiles) dispatchGlow(groups as GlowBindings, encoder, tiles, copies);
	present(groups, encoder, texture, globals, rest, groups.source ? length - count * stride : 0, count, background);
}

export function maskBindings(
	programs: Programs,
	pages: GPUTextureView,
	buffer: GPUBuffer,
	edges: GPUBuffer,
	atlas: GPUTextureView,
	scratch: GPUTextureView,
	globals: GPUBuffer,
	empty: GPUTextureView,
	layers: GPUTextureView[][],
	pageTexture: GPUTexture & { readonly format: keyof Programs["pages"] },
) {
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
		finer: [] as GPUBindGroup[],
	};
}

// After the layer/start/count triples, each mip update carries its
// level, layer and scissor rectangle. Adjacent draws share one pass.
function downsample(groups: MaskBindings, encoder: GPUCommandEncoder, ranges: Uint32Array, start: number) {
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
	groups: MaskBindings,
	kind: number,
	hdr: boolean,
	texture: GPUTexture,
	globals: GPUBuffer,
	rest: Strips,
	pointer: number,
	length: number,
	edgesPtr: number,
	edgesLength: number,
	offset: number,
	ranges: Uint32Array,
	lineCount: number,
	glow: GlowBindings | undefined,
	tiles: number,
	copies: Uint32Array | undefined,
	count: number,
	sources: number,
	dirty: number,
	partial: boolean,
) {
	const { programs, buffer, edges, atlas, scratch, masks, coverage, jobs, across, down } = groups;
	const { device, stride, region, compose, clear, filter } = programs;
	programs.text = canvasPipeline(programs, kind, hdr);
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
