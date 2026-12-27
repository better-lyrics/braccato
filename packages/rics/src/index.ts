import { type CompileError, compileWithDetails } from "rics";

import { type AnimationBindings, animationCss } from "./animations.js";
export type { AnimationBindings, LyricAnimation } from "./animations.js";
export type { CompileError };

export interface CompileOptions {
	animations?: AnimationBindings;
	timeout?: number;
	maxIterations?: number;
	hardTimeout?: number;
}

export interface CompileResult {
	css: string;
	errors: CompileError[];
	timedOut: boolean;
}

function failure(css: string, message: string, timedOut: boolean): CompileResult {
	// Keep the numeric code for failures outside the RICS compiler.
	const code = 0 as unknown as CompileError["code"];
	return { css, errors: [{ type: "error", code, message }], timedOut };
}

export function compileRics(sourceCode: string, options: CompileOptions = {}): CompileResult {
	const { timeout = 3000, maxIterations = 10000, hardTimeout = 5000 } = options;

	try {
		const startTime = performance.now();
		const result = compileWithDetails(sourceCode, { timeout, maxIterations });
		const elapsed = performance.now() - startTime;

		if (elapsed > hardTimeout) {
			const message = `Compilation timeout: took ${elapsed.toFixed(0)}ms (limit: ${hardTimeout}ms)`;
			return failure(sourceCode, message, true);
		}

		const css = result.errors.length
			? sourceCode
			: result.css + (options.animations ? animationCss(options.animations) : "");
		return { css, errors: result.errors, timedOut: false };
	} catch (error) {
		return failure(sourceCode, error instanceof Error ? error.message : String(error), false);
	}
}

export function compileRicsToCSS(sourceCode: string, options: CompileOptions = {}): string {
	return compileRics(sourceCode, options).css;
}
