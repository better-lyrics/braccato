// -- Helpers ------------------------------------------------------------------

const COLON = 58;
const DOT = 46;
const LONGEST_PLAIN = 15;

// The number a run of ASCII digits spells; NaN when it holds anything else or nothing.
function digitsBetween(text: string, from: number, to: number): number {
	let value = from < to ? 0 : Number.NaN;
	for (let index = from; index < to; index++) {
		const digit = text.charCodeAt(index) - 48;
		if (digit < 0 || digit > 9) return Number.NaN;
		value = value * 10 + digit;
	}
	return value;
}

// Up to two colons and an optional three-digit fraction, as nearly every time is written; NaN for the rest. An import
// reads several times per syllable, so this makes no strings.
function plainTimestamp(timestamp: string): number {
	const { length } = timestamp;
	const dot = length - 4;
	const hasFraction = timestamp.charCodeAt(dot) === DOT;
	const end = hasFraction ? dot : length;
	let whole = 0;
	let from = 0;
	let colons = 0;
	for (let index = 0; index < end; index++) {
		if (timestamp.charCodeAt(index) !== COLON) continue;
		whole = (whole + digitsBetween(timestamp, from, index)) * 60;
		from = index + 1;
		colons++;
	}
	if (colons > 2 || length > LONGEST_PLAIN) return Number.NaN;
	const seconds = whole + digitsBetween(timestamp, from, end);
	return hasFraction ? seconds + digitsBetween(timestamp, dot + 1, length) / 1000 : seconds;
}

// -- Functions ----------------------------------------------------------------

function parseTtmlTimestamp(timestamp: string): number {
	// Format: HH:MM:SS.mmm or MM:SS.mmm or SS.mmm
	if (!timestamp) return 0;

	const plain = plainTimestamp(timestamp);
	if (!Number.isNaN(plain)) return plain;

	const parts = timestamp.split(":");
	if (parts.length === 3) {
		// HH:MM:SS.mmm
		const hours = Number.parseInt(parts[0], 10);
		const minutes = Number.parseInt(parts[1], 10);
		const [secs, ms] = parts[2].split(".");
		const seconds = Number.parseInt(secs, 10);
		const millis = ms ? Number.parseInt(ms.padEnd(3, "0"), 10) : 0;
		return hours * 3600 + minutes * 60 + seconds + millis / 1000;
	}
	if (parts.length === 2) {
		// MM:SS.mmm
		const minutes = Number.parseInt(parts[0], 10);
		const [secs, ms] = parts[1].split(".");
		const seconds = Number.parseInt(secs, 10);
		const millis = ms ? Number.parseInt(ms.padEnd(3, "0"), 10) : 0;
		return minutes * 60 + seconds + millis / 1000;
	}
	// SS.mmm
	const [secs, ms] = timestamp.split(".");
	const seconds = Number.parseInt(secs, 10);
	const millis = ms ? Number.parseInt(ms.padEnd(3, "0"), 10) : 0;
	return seconds + millis / 1000;
}

// -- Exports ------------------------------------------------------------------

export { parseTtmlTimestamp };
