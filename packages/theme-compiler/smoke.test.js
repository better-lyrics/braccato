import assert from "node:assert/strict";
import test from "node:test";
import * as compiler from "@braccato/theme-compiler";

test("Node loads the compiler and editor API without a bundler", () => {
	const source = "@lyrics { line { opacity: 0.5; } }";
	assert.deepEqual(compiler.compile_lyrics(source).errors, []);
	assert.ok(compiler.compile_lyrics("@lyrics { line { bad: 0; } }").errors.length);
	assert.ok(compiler.describe_lyrics(source, source.indexOf("opacity")));
	assert.ok(compiler.complete_lyrics("@lyrics { line { op", "op", "").some((item) => item.label === "opacity"));
});
