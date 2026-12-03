import { readdirSync } from "node:fs";
import { resolve } from "node:path";
import { defineConfig } from "vite";
import dts from "vite-plugin-dts";

const isWatch = process.argv.includes("--watch") || process.argv.includes("-w");

const sourceRoot = resolve(__dirname, "src");
const entries = readdirSync(sourceRoot, { recursive: true, encoding: "utf8" })
	.filter((file) => file.endsWith(".ts") && !file.endsWith(".test.ts"))
	.map((file) => resolve(sourceRoot, file));

export default defineConfig({
	plugins: [dts({ include: ["src"], exclude: ["src/**/*.test.ts"] })],
	build: {
		emptyOutDir: !isWatch,
		minify: false,
		lib: {
			entry: entries,
			formats: ["es"],
		},
		rollupOptions: {
			external: [/^fast-xml-parser/],
			output: {
				preserveModules: true,
				preserveModulesRoot: "src",
				entryFileNames: "[name].js",
			},
		},
	},
});
