// -- Helpers ------------------------------------------------------------------

function isRecord(value: unknown): value is Record<string, unknown> {
	return typeof value === "object" && value !== null;
}

// -- Comparison ---------------------------------------------------------------

function isStructurallyEqual(a: unknown, b: unknown, sameNumber?: (a: number, b: number) => boolean): boolean {
	if (Object.is(a, b)) return true;
	if (sameNumber && typeof a === "number" && typeof b === "number") return sameNumber(a, b);
	if (Array.isArray(a) || Array.isArray(b)) {
		return (
			Array.isArray(a) &&
			Array.isArray(b) &&
			a.length === b.length &&
			a.every((item, index) => isStructurallyEqual(item, b[index], sameNumber))
		);
	}
	if (!isRecord(a) || !isRecord(b)) return false;
	// Missing and undefined are equal, so check every key, including keys only b supplies.
	const keys = Object.keys(a);
	const otherKeys = Object.keys(b);
	for (const key of keys) {
		if (!isStructurallyEqual(a[key], b[key], sameNumber)) return false;
	}
	for (let index = 0; index < otherKeys.length; index++) {
		const key = otherKeys[index];
		if (keys[index] === key || Object.prototype.propertyIsEnumerable.call(a, key)) continue;
		if (!isStructurallyEqual(a[key], b[key], sameNumber)) return false;
	}
	return true;
}

// -- Exports ------------------------------------------------------------------

export { isStructurallyEqual };
