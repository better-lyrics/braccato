// Compile a device's pipelines away from the GPU process's main thread, before a frame needs them.

// `run` with the device's own calls to make pipelines replaced.
function replacing(device, render, compute, run) {
	device.createRenderPipeline = render;
	device.createComputePipeline = compute;
	try {
		run();
	} finally {
		Reflect.deleteProperty(device, "createRenderPipeline");
		Reflect.deleteProperty(device, "createComputePipeline");
	}
}

// Everything js/commands.js draws with. `made` holds each pipeline and what it was made from.
function programs(device, memory, palette, made) {
	const filter = { magFilter: "linear", minFilter: "linear" };
	const pipeline = (label) => made.get(label)?.pipeline;
	const instance = (label) => made.get(label).descriptor.vertex.buffers[0].arrayStride;
	return {
		device,
		memory,
		palette,
		made,
		line: device.createSampler({ ...filter, mipmapFilter: "linear" }),
		blur: device.createSampler(filter),
		// Any small glow, then only compact ones.
		glow: [pipeline("glow"), pipeline("compact glow")],
		// By the format of the pages.
		pages: {
			r8unorm: { masks: pipeline("glyph masks"), reducer: pipeline("a line's mip levels") },
			rgba8unorm: { masks: pipeline("weighted glyph masks"), reducer: pipeline("a line's weighted mip levels") },
		},
		compose: pipeline("quads into the atlas"),
		clear: pipeline("clear blur regions"),
		filter: pipeline("blur"),
		stride: instance("quads into the atlas"),
		region: instance("blur"),
	};
}

// Compiles the pipelines that wgpu makes in `describe`, next to the `previous` ones it leaves out.
export async function compile(device, memory, palette, previous, describe) {
	const made = new Map(previous?.made);
	const compiling = [];
	const take = (compileAsync) => (descriptor) => {
		const entry = { descriptor };
		made.set(descriptor.label, entry);
		compiling.push(
			compileAsync.call(device, descriptor).then((pipeline) => {
				entry.pipeline = pipeline;
			}),
		);
	};
	replacing(device, take(device.createRenderPipelineAsync), take(device.createComputePipelineAsync), describe);
	await Promise.all(compiling);
	return programs(device, memory, palette, made);
}

// Lets wgpu make the same ones again in `make`, and gives it those compiled.
export function adopt({ device, made }, make) {
	const compiled = ({ label }) => made.get(label).pipeline;
	replacing(device, compiled, compiled, make);
}

// The pipelines that wgpu makes in `make`, at once, next to the previous ones it leaves out.
export function change({ device, memory, palette, made: previous }, make) {
	const made = new Map(previous);
	const keep = (create) => (descriptor) => {
		const pipeline = create.call(device, descriptor);
		made.set(descriptor.label, { descriptor, pipeline });
		return pipeline;
	};
	replacing(device, keep(device.createRenderPipeline), keep(device.createComputePipeline), make);
	return programs(device, memory, palette, made);
}

// As `Kind` in commands.rs. For these a cheaper shader than the full one will do.
const FRAGMENTS = ["fs_hdr_text", "fs_hdr_text", "fs_panels"];

// The pipeline for the canvas. The cheaper ones that not every theme needs are compiled when one
// first does, and the full shader draws the same picture until then.
export function canvasPipeline({ device, made }, kind, hdr) {
	if (!hdr && kind === 0) return made.get("text onto the canvas").pipeline;
	const full = made.get(hdr ? "quads into the atlas" : "quads onto the canvas");
	const entryPoint = FRAGMENTS[kind];
	if (!entryPoint) return full.pipeline;
	full.parts ??= new Map();
	if (!full.parts.has(entryPoint)) {
		full.parts.set(entryPoint, null);
		const { label, vertex, fragment } = full.descriptor;
		device
			.createRenderPipelineAsync({
				...full.descriptor,
				label: `${label}: ${entryPoint}`,
				vertex: { ...vertex, entryPoint: "vs_main" },
				fragment: { ...fragment, entryPoint },
			})
			.then(
				(pipeline) => full.parts.set(entryPoint, pipeline),
				() => {},
			);
	}
	return full.parts.get(entryPoint) ?? full.pipeline;
}
