import { withoutSplitCharacter } from "./split-character-text";

// -- Functions ----------------------------------------------------------------

// Normalizes a word's text for diff comparison: strips split characters and
// trailing whitespace so "love" matches "love " etc.
function wordKey(text: string, splitChar: string): string {
	return (text.includes(splitChar) ? withoutSplitCharacter(text, splitChar) : text).trim();
}

// Standard longest-common-subsequence pairs. Returns [(beforeIdx, afterIdx), ...]
// in ascending order. Used to align unchanged words across a source structural edit.
// A shared start pairs in place first, so a repeated item added after it is the new one, not the old ones moved.
function lcsPairs<T>(a: T[], b: T[]): Array<[number, number]> {
	const common = Math.min(a.length, b.length);
	let prefix = 0;
	while (prefix < common && a[prefix] === b[prefix]) prefix++;
	let suffix = 0;
	while (suffix < common - prefix && a[a.length - 1 - suffix] === b[b.length - 1 - suffix]) suffix++;
	const m = a.length - prefix - suffix;
	const n = b.length - prefix - suffix;
	const pairs: Array<[number, number]> = [];
	for (let index = 0; index < suffix; index++) pairs.push([a.length - 1 - index, b.length - 1 - index]);
	if (m > 0 && n > 0) {
		const width = n + 1;
		const dp = new Uint32Array((m + 1) * width);
		for (let i = 1; i <= m; i++) {
			const word = a[prefix + i - 1];
			const row = i * width;
			for (let j = 1; j <= n; j++) {
				const at = row + j;
				dp[at] = word === b[prefix + j - 1] ? dp[at - width - 1] + 1 : Math.max(dp[at - width], dp[at - 1]);
			}
		}
		let i = m;
		let j = n;
		while (i > 0 && j > 0) {
			if (a[prefix + i - 1] === b[prefix + j - 1]) {
				pairs.push([prefix + i - 1, prefix + j - 1]);
				i--;
				j--;
			} else if (dp[(i - 1) * width + j] >= dp[i * width + j - 1]) {
				i--;
			} else {
				j--;
			}
		}
	}
	for (let index = prefix - 1; index >= 0; index--) pairs.push([index, index]);
	pairs.reverse();
	return pairs;
}

// -- Exports ------------------------------------------------------------------

export { lcsPairs, wordKey };
