let languageNames: Intl.DisplayNames | undefined;

function normalizeLanguageTag(input: string): string | undefined {
	const trimmed = input.trim();
	if (!trimmed) return undefined;
	try {
		return Intl.getCanonicalLocales(trimmed)[0];
	} catch (error) {
		if (error instanceof RangeError) return undefined;
		throw error;
	}
}

function isValidLanguageTag(input: string): boolean {
	return normalizeLanguageTag(input) !== undefined;
}

function languageName(code: string): string {
	languageNames ??= new Intl.DisplayNames(["en"], { type: "language", fallback: "code" });
	return languageNames.of(code) ?? code;
}

export { isValidLanguageTag, languageName, normalizeLanguageTag };
