// Record the common WebGPU upload, glow pass and text pass in one call from
// Wasm. Rust still selects the shaders, packs the records, acquires the surface
// and decides whether a frame needs the general wgpu encoder.
export function glowPipelines(device, format, textSource, glowSource, stride) {
	const module = device.createShaderModule({ code: textSource });
	const over = { srcFactor: "one", dstFactor: "one-minus-src-alpha" };
	const attributes = Array.from({ length: stride / 16 }, (_, index) => ({
		format: "float32x4",
		offset: index * 16,
		shaderLocation: index + 1,
	}));
	const text = device.createRenderPipeline({
		label: "batched text",
		layout: "auto",
		vertex: { module, entryPoint: "vs_text", buffers: [{ arrayStride: stride, stepMode: "instance", attributes }] },
		fragment: { module, entryPoint: "fs_text", targets: [{ format, blend: { color: over, alpha: over } }] },
		primitive: { topology: "triangle-strip" },
	});
	const glow = device.createComputePipeline({
		label: "batched glow",
		layout: "auto",
		compute: { module: device.createShaderModule({ code: glowSource }), entryPoint: "cs_main" },
	});
	const filter = { magFilter: "linear", minFilter: "linear" };
	const line = device.createSampler({ ...filter, mipmapFilter: "linear" });
	const blur = device.createSampler(filter);
	return { device, text, glow, line, blur, stride };
}

function bind(device, pipeline, ...resources) {
	return device.createBindGroup({
		layout: pipeline.getBindGroupLayout(0),
		entries: resources.map((resource, binding) => ({ binding, resource })),
	});
}

// Owned by the same page bindings as the wgpu path. Buffer growth and page
// replacement both discard the groups. The two canvases have separate uniforms.
export function glowBindings(pipelines, pages, atlas, buffer, size) {
	const { device, glow, line } = pipelines;
	const source = bind(device, glow, { buffer, size }, pages, line, atlas);
	const targets = new Map();
	return { pipelines, pages, atlas, buffer, source, targets };
}

export function submitGlow(groups, texture, globals, data, x, y, depth, count) {
	const { pipelines, pages, atlas, buffer, source, targets } = groups;
	const { device, text, glow, line, blur, stride } = pipelines;
	let target = targets.get(globals);
	if (!target) {
		target = bind(device, text, { buffer: globals }, pages, line, atlas, blur);
		targets.set(globals, target);
	}

	// writeBuffer copies the Wasm slice before it returns. The text instances
	// immediately follow the variable-length list of glow sources.
	device.queue.writeBuffer(buffer, 0, data);
	const encoder = device.createCommandEncoder();
	const compute = encoder.beginComputePass();
	compute.setPipeline(glow);
	compute.setBindGroup(0, source);
	compute.dispatchWorkgroups(x, y, depth);
	compute.end();

	const pass = encoder.beginRenderPass({
		colorAttachments: [{ view: texture.createView(), loadOp: "clear", storeOp: "store", clearValue: [0, 0, 0, 0] }],
	});
	pass.setPipeline(text);
	pass.setBindGroup(0, target);
	pass.setVertexBuffer(0, buffer, data.byteLength - count * stride);
	pass.draw(4, count);
	pass.end();
	device.queue.submit([encoder.finish()]);
}
