export function stringSimilarity(str1: string, str2: string, substringLength = 2, caseSensitive = false): number {
	const a = caseSensitive ? str1 : str1.toLowerCase();
	const b = caseSensitive ? str2 : str2.toLowerCase();
	if (a.length < substringLength || b.length < substringLength) return 0;

	if (substringLength === 2 && a === b) return 1;

	// A pair of UTF-16 code units fits exactly in 32 bits, including surrogates.
	const keyAt = (text: string, i: number) =>
		substringLength === 2
			? (text.charCodeAt(i) << 16) | text.charCodeAt(i + 1)
			: text.substring(i, i + substringLength);
	const map = new Map<string | number, number>();
	for (let i = 0; i < a.length - (substringLength - 1); i++) {
		const key = keyAt(a, i);
		map.set(key, (map.get(key) ?? 0) + 1);
	}

	let match = 0;
	for (let j = 0; j < b.length - (substringLength - 1); j++) {
		const key = keyAt(b, j);
		const count = map.get(key) ?? 0;
		if (count > 0) {
			map.set(key, count - 1);
			match++;
		}
	}

	return (match * 2) / (a.length + b.length - (substringLength - 1) * 2);
}

export function createSimilarityValidator(referenceText: string, threshold = 0.5) {
	return (result: { lyrics: { words: string }[] | null }) => {
		if (!result.lyrics || result.lyrics.length === 0) return false;

		const resultText = result.lyrics.map((l) => l.words).join("\n");
		const similarity = stringSimilarity(referenceText, resultText);
		return similarity >= threshold;
	};
}
