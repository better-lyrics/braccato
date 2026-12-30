import { execFileSync } from "node:child_process";
import { createRequire } from "node:module";

const tsc = createRequire(import.meta.url).resolve("typescript/bin/tsc");

// Emit only the browser modules. The public declarations in js/ are maintained separately.
export function buildWeb() {
	execFileSync(process.execPath, [tsc, "-p", "tsconfig.web.json"], {
		cwd: new URL("../", import.meta.url),
		stdio: "inherit",
	});
}
