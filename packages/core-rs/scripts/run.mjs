// Runs a Rust step of this package, or skips it with a notice when the toolchain is missing.
//
// The rest of the workspace builds with Node alone, so a contributor without Rust should still get
// through `pnpm build`, `pnpm lint` and `pnpm test`. CI and the release set BRACCATO_REQUIRE_RUST,
// which turns the skip into a failure: a published package without its wasm would be broken.
//
//   node scripts/run.mjs build             wasm-pack into pkg/
//   node scripts/run.mjs build:profiling   the same, keeping function names for CPU profiles
//   node scripts/run.mjs lint              cargo fmt --check, and clippy with warnings as errors
//   node scripts/run.mjs test              cargo test --lib
//
// Turbo does not cache these (see turbo.json): a run that skipped would be replayed as a success
// once Rust is installed, and Cargo already rebuilds only what changed.

import { cpSync, readFileSync, writeFileSync } from "node:fs";
import { runRust } from "../../../scripts/rust.mjs";

const WASM_PACK = ["wasm-pack", "build", "--target", "web", "--no-pack", "--out-dir"];

const WEBGL = [
	...WASM_PACK,
	"pkg/webgl",
	"--release",
	"--out-name",
	"braccato_gl",
	"--no-default-features",
	"--features",
	"webgl",
];
const STEPS = {
	build: {
		needs: ["cargo", "wasm-pack"],
		run: [[...WASM_PACK, "pkg", "--release"], WEBGL],
	},
	"build:profiling": {
		needs: ["cargo", "wasm-pack"],
		run: [[...WASM_PACK, "pkg", "--profiling"], WEBGL],
	},
	lint: {
		needs: ["cargo", "rustfmt", "cargo-clippy"],
		run: [
			["cargo", "fmt", "--check"],
			["cargo", "clippy", "--all-targets", "--", "-D", "warnings"],
			[
				"cargo",
				"clippy",
				"--target",
				"wasm32-unknown-unknown",
				"--no-default-features",
				"--features",
				"webgl",
				"--",
				"-D",
				"warnings",
			],
			["cargo", "clippy", "--target", "wasm32-unknown-unknown", "--", "-D", "warnings"],
		],
	},
	test: {
		needs: ["cargo"],
		run: [["cargo", "test", "--lib"]],
	},
};

// wgpu panics on a WebGL2 context from another window, whose class is not this window's.
function allowForeignContexts(path) {
	const check = "arg0 instanceof WebGL2RenderingContext";
	const parts = readFileSync(path, "utf8").split(check);
	if (parts.length !== 2) throw new Error(`${path}: expected one "${check}", found ${parts.length - 1}`);
	writeFileSync(path, parts.join('Object.prototype.toString.call(arg0) === "[object WebGL2RenderingContext]"'));
}

runRust(STEPS);

if (process.argv[2].startsWith("build")) {
	allowForeignContexts("pkg/webgl/braccato_gl.js");
	cpSync("target/dictionaries", "pkg/dictionaries", { recursive: true });
	cpSync("fonts/UNICODE-LICENSE.txt", "pkg/dictionaries/UNICODE-LICENSE.txt");
}
