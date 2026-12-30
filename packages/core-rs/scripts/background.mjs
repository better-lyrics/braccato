// Keep the optional renderer independent of the lyric Wasm and its device.
// Embed its small module once so existing hosts can keep the same two URLs
// and createWebGLBackground remains synchronous.
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { runRust } from "../../../scripts/rust.mjs";

export function buildBackground() {
	const web = fileURLToPath(new URL("../background/target/web/", import.meta.url));
	runRust(
		{
			background: {
				needs: ["cargo", "wasm-pack"],
				run: [
					[
						"wasm-pack",
						"build",
						"background",
						"--target",
						"no-modules",
						"--no-pack",
						"--out-dir",
						web,
						"--release",
						"--out-name",
						"engine",
					],
				],
			},
		},
		"background",
	);
	execFileSync(
		process.execPath,
		[fileURLToPath(import.meta.resolve("typescript/bin/tsc")), "-p", "tsconfig.background.json"],
		{ stdio: "inherit" },
	);
	const path = new URL("../dist/background.js", import.meta.url);
	const source = readFileSync(path, "utf8");
	const wgsl = ["background", "background-web", "color"]
		.map((name) => readFileSync(new URL(`../src/shaders/${name}.wgsl`, import.meta.url), "utf8"))
		.join("\n");
	const glue = readFileSync(`${web}engine.js`, "utf8");
	const bytes = readFileSync(`${web}engine_bg.wasm`, "base64");
	writeFileSync(
		path,
		glue +
			source
				.replace('"__BACKGROUND_WGSL__"', () => JSON.stringify(wgsl))
				.replace('"__BACKGROUND_WASM__"', () => JSON.stringify(bytes)),
	);
}
