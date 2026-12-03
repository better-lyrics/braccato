import { readFileSync, readdirSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { describe, expect, it } from "vitest";

// -- Helpers ------------------------------------------------------------------

const PACKAGE_ROOT = resolve(__dirname);
const LINE_BUDGET = 300;

// Static (`from "x"`), side-effect (`import "x"` at a line start) and dynamic (`import("x")`) imports. The word
// "import" inside a string, as in a test title, is not one.
const IMPORT_SPECIFIER = /\bfrom\s*["']([^"']+)["']|\bimport\s*\(\s*["']([^"']+)["']|^\s*import\s*["']([^"']+)["']/gm;

const PACKAGE_DEPENDENCIES: ReadonlySet<string> = new Set(["fast-xml-parser"]);

const sourceFiles = readdirSync(PACKAGE_ROOT, { recursive: true, encoding: "utf8" })
	.filter((file) => file.endsWith(".ts") && !file.endsWith(".test.ts"))
	.map((file) => join(PACKAGE_ROOT, file));

function importSpecifiers(source: string): string[] {
	return [...source.matchAll(IMPORT_SPECIFIER)].map((match) => match[1] ?? match[2] ?? match[3]);
}

function isPackageInternal(file: string, specifier: string): boolean {
	if (specifier.startsWith("node:") || PACKAGE_DEPENDENCIES.has(specifier)) return true;
	if (!specifier.startsWith(".")) return false;
	return !relative(PACKAGE_ROOT, resolve(dirname(file), specifier)).startsWith("..");
}

// -- Tests --------------------------------------------------------------------

describe("package boundary", () => {
	it("imports only itself, node built-ins and its own dependencies", () => {
		const offenders = sourceFiles.flatMap((file) =>
			importSpecifiers(readFileSync(file, "utf8"))
				.filter((specifier) => !isPackageInternal(file, specifier))
				.map((specifier) => `${relative(PACKAGE_ROOT, file)}: ${specifier}`),
		);
		expect(offenders).toEqual([]);
	});

	it(`keeps every source file under ${LINE_BUDGET} lines`, () => {
		const overBudget = sourceFiles
			.map((file) => ({
				file: relative(PACKAGE_ROOT, file),
				lines: readFileSync(file, "utf8").trimEnd().split("\n").length,
			}))
			.filter(({ lines }) => lines > LINE_BUDGET);
		expect(overBudget).toEqual([]);
	});
});
