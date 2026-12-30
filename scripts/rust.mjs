import { spawnSync } from "node:child_process";
import { rmSync } from "node:fs";

export function runRust(steps, commandName = process.argv[2]) {
	const step = steps[commandName];
	if (!step) {
		console.error(`usage: node ${process.argv[1]} ${Object.keys(steps).join(" | ")}`);
		process.exit(2);
	}

	const missing = step.needs.filter((tool) => spawnSync(tool, ["--version"], { stdio: "ignore" }).error);
	if (missing.length > 0) {
		const message = `${process.env.npm_package_name ?? process.cwd()}: ${missing.join(" and ")} not installed. See packages/core-rs/README.md.`;
		if (process.env.BRACCATO_REQUIRE_RUST) {
			console.error(message);
			process.exit(1);
		}
		console.warn(`${message} Skipped.`);
		process.exit(0);
	}

	for (const [command, ...args] of step.run) {
		const fastWasm = command === "wasm-pack" && process.env.BRACCATO_FAST_WASM === "1";
		if (fastWasm) args.splice(1, 0, "--no-opt");
		const result = spawnSync(command, args, {
			stdio: "inherit",
			env: fastWasm
				? {
						...process.env,
						CARGO_PROFILE_RELEASE_LTO: "off",
						CARGO_PROFILE_RELEASE_CODEGEN_UNITS: "16",
						CARGO_PROFILE_RELEASE_OPT_LEVEL: "1",
					}
				: process.env,
		});
		if (result.status !== 0) process.exit(result.status ?? 1);
		// wasm-pack adds a nested "*" ignore file that strips the binaries
		// from npm pack. The package's own .gitignore already excludes pkg/.
		if (command === "wasm-pack") rmSync(`${args[args.indexOf("--out-dir") + 1]}/.gitignore`, { force: true });
	}
}
