import { spawnSync } from "node:child_process";
import { rmSync } from "node:fs";

export function runRust(steps) {
	const step = steps[process.argv[2]];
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
		const result = spawnSync(command, args, { stdio: "inherit" });
		if (result.status !== 0) process.exit(result.status ?? 1);
		// wasm-pack adds a nested "*" ignore file that strips the binaries
		// from npm pack. The package's own .gitignore already excludes pkg/.
		if (command === "wasm-pack") rmSync(`${args[args.indexOf("--out-dir") + 1]}/.gitignore`, { force: true });
	}
}
