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

test("diagnostics select only the invalid token in UTF-16 and offer safe edits", () => {
	const cases = [
		["line {font-size: responsive(2rem, 900xp 3rem);}", "xp", "LY003", "breakpoint", "px"],
		["line {focus {opacity-step: duration -1 0s;}}", "-1", "LY003", "a positive ratio", null],
		["word {active-opacity: 3;}", "3", "LY003", "a number between", null],
		["@keyframes a {to {opacity: 1;}} letter {animation: a 150mss;}", "mss", "LY003", "a time", "ms"],
		["letter {opacity: 1 + ✨;}", "✨", "LY006", "found", null],
		["word { pulse { attack: 20px; } }", "px", "LY003", "a time like", null],
		["word { pulse { attack: 20mss; } }", "mss", "LY003", "found `mss`", "ms"],
		["word { pulse { attack: syllable.duraton; } }", "syllable.duraton", "LY006", "Unknown input", "syllable.duration"],
		["singer(v2) { color: orangee; }", "orangee", "LY003", "Unknown color", "orange"],
		["singer(v2) { active-color: #12xz; }", "x", "LY003", "hexadecimal digit", null],
		["line { color: oragne; }", "oragne", "LY003", "Unknown color", "orange"],
		["line { color: #aGf; }", "G", "LY003", "hexadecimal digit", null],
		["line { transition: 200ms cubic-bezier(1,2,3); }", "cubic-bezier", "LY003", "takes 4 numbers, got 3", null],
		["line { transition: 200ms cubic-bezier(0, bad, 1, 1); }", "bad", "LY003", "a number", null],
		["line { transition: 200ms ease-otu; }", "ease-otu", "LY003", "Unknown easing", "ease-out"],
		["letter { opacity: combine(1 + letter.duraton); }", "letter.duraton", "LY006", "Unknown input", "letter.duration"],
		["letter { opacity: letter.count; }", "letter.count", "LY006", "no longer supported", "syllable.letters"],
		["letter { opacity: (1 + 2; }", "(", "LY001", "Unclosed", null],
		["letter { opacity: 1 / 0; }", "0", "LY006", "Division by zero", null],
		["line { focus { blur: 1px 2xp 3px; } }", "xp", "LY003", "a number or length", "px"],
		["letter { text-shadow: 1px 2px 3px oragne; }", "oragne", "LY003", "Unknown color", "orange"],
		[
			"line:active { backdrop: linear-gradient(to bottom, red, oragne); }",
			"oragne",
			"LY003",
			"Unknown color",
			"orange",
		],
		["@keyframes a { to { transform: scale(1) translateX(3pt); } }", "pt", "LY003", "a length", null],
	];
	for (const [body, token, code, message, fix] of cases) {
		const source = `/* 🎵 */\r\n@lyrics { ${body} }`;
		const [issue] = compiler.compile_lyrics(source).errors;
		assert.ok(issue, body);
		assert.equal(source.slice(issue.from, issue.to), token, body);
		assert.equal(issue.code, code, body);
		assert.ok(issue.message.includes(message), issue.message);
		assert.equal(issue.replacement ?? null, fix, body);
		if (fix) {
			const fixed = source.slice(0, issue.from) + fix + source.slice(issue.to);
			assert.deepEqual(compiler.compile_lyrics(fixed).errors, [], fixed);
		}
	}
});
