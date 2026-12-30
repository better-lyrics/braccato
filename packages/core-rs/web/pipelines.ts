// Compile a device's pipelines away from the GPU process's main thread, before a frame needs them.

type Descriptor = GPURenderPipelineDescriptor | GPUComputePipelineDescriptor;
type Pipeline = GPURenderPipeline | GPUComputePipeline;

interface Entry {
	descriptor: Descriptor;
	pipeline?: Pipeline;
	parts?: Map<string, GPURenderPipeline | null>;
}
type Made = Map<string, Entry>;
export type Programs = ReturnType<typeof programs> & {
	text?: GPURenderPipeline;
	needsView?: boolean;
};

// `run` with the device's own calls to make pipelines replaced.
function replacing(
	device: GPUDevice,
	render: (descriptor: GPURenderPipelineDescriptor) => GPURenderPipeline | undefined,
	compute: (descriptor: GPUComputePipelineDescriptor) => GPUComputePipeline | undefined,
	run: () => void,
) {
	// During description wgpu discards the return values. Adoption and
	// synchronous changes return the actual pipelines.
	device.createRenderPipeline = render as GPUDevice["createRenderPipeline"];
	device.createComputePipeline = compute as GPUDevice["createComputePipeline"];
	try {
		run();
	} finally {
		Reflect.deleteProperty(device, "createRenderPipeline");
		Reflect.deleteProperty(device, "createComputePipeline");
	}
}

// Everything js/commands.js draws with. `made` holds each pipeline and what it was made from.
function programs(device: GPUDevice, memory: WebAssembly.Memory, palette: GPUBuffer, made: Made) {
	const filter: GPUSamplerDescriptor = { magFilter: "linear", minFilter: "linear" };
	// The two glow labels are optional compute pipelines. All other labels
	// here are render pipelines that wgpu always creates.
	const pipeline = <Label extends string>(label: Label) =>
		made.get(label)?.pipeline as Label extends "glow" | "compact glow"
			? GPUComputePipeline | undefined
			: GPURenderPipeline;
	const instance = (label: string) =>
		(made.get(label)!.descriptor as GPURenderPipelineDescriptor & { vertex: { buffers: GPUVertexBufferLayout[] } })
			.vertex.buffers[0].arrayStride;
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
export async function compile(
	device: GPUDevice,
	memory: WebAssembly.Memory,
	palette: GPUBuffer,
	previous: Programs | undefined,
	describe: () => void,
) {
	const made = new Map(previous?.made);
	const compiling: Promise<void>[] = [];
	const take =
		<D extends Descriptor>(compileAsync: (descriptor: D) => Promise<Pipeline>) =>
		(descriptor: D): undefined => {
			const entry: Entry = { descriptor };
			made.set(descriptor.label!, entry);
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
export function adopt({ device, made }: Programs, make: () => void) {
	const compiled = <D extends Descriptor>({ label }: D) =>
		made.get(label!)!.pipeline as D extends GPURenderPipelineDescriptor ? GPURenderPipeline : GPUComputePipeline;
	replacing(device, compiled, compiled, make);
}

// The pipelines that wgpu makes in `make`, at once, next to the previous ones it leaves out.
export function change({ device, memory, palette, made: previous }: Programs, make: () => void) {
	const made = new Map(previous);
	const keep =
		<D extends Descriptor, P extends Pipeline>(create: (descriptor: D) => P) =>
		(descriptor: D) => {
			const pipeline = create.call(device, descriptor);
			made.set(descriptor.label!, { descriptor, pipeline });
			return pipeline;
		};
	replacing(device, keep(device.createRenderPipeline), keep(device.createComputePipeline), make);
	return programs(device, memory, palette, made);
}

// As `Kind` in commands.rs. For these a cheaper shader than the full one will do.
const FRAGMENTS = ["fs_hdr_text", "fs_hdr_text", "fs_panels"];

// The pipeline for the canvas. The cheaper ones that not every theme needs are compiled when one
// first does, and the full shader draws the same picture until then.
export function canvasPipeline({ device, made }: Programs, kind: number, hdr: boolean): GPURenderPipeline {
	if (!hdr && kind === 0) return made.get("text onto the canvas")!.pipeline as GPURenderPipeline;
	const full = made.get(hdr ? "quads into the atlas" : "quads onto the canvas") as Entry & {
		descriptor: GPURenderPipelineDescriptor;
		pipeline: GPURenderPipeline;
	};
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
				fragment: { ...fragment!, entryPoint },
			})
			.then(
				(pipeline) => full.parts!.set(entryPoint, pipeline),
				() => {},
			);
	}
	return full.parts.get(entryPoint) ?? full.pipeline;
}
