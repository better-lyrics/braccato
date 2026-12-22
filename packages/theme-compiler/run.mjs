import { runRust } from "../../scripts/rust.mjs";

runRust({
	build: {
		needs: ["cargo", "wasm-pack"],
		run: [
			["wasm-pack", "build", "--release", "--target", "web", "--no-pack", "--out-dir", "dist", "--locked"],
			["cargo", "run", "--locked", "--example", "reference"],
			["node", "--test", "smoke.test.js"],
		],
	},
	lint: {
		needs: ["cargo", "rustfmt", "cargo-clippy"],
		run: [
			["cargo", "fmt", "--all", "--check"],
			["cargo", "clippy", "--locked", "--workspace", "--all-targets", "--", "-D", "warnings"],
			["cargo", "clippy", "--locked", "--target", "wasm32-unknown-unknown", "--", "-D", "warnings"],
		],
	},
	test: {
		needs: ["cargo"],
		run: [["cargo", "test", "--workspace", "--locked"]],
	},
});
