// -- Functions ----------------------------------------------------------------

function parseTtmlTimestamp(timestamp: string): number {
	// Format: HH:MM:SS.mmm or MM:SS.mmm or SS.mmm
	if (!timestamp) return 0;

	// parseInt stops at the next separator, so a timed span needs no arrays of split fields.
	let rest = timestamp;
	let seconds = Number.parseInt(rest, 10);
	const first = timestamp.indexOf(":");
	if (first !== -1) {
		const second = timestamp.indexOf(":", first + 1);
		if (second === -1) {
			rest = timestamp.slice(first + 1);
			seconds = seconds * 60 + Number.parseInt(rest, 10);
		} else if (timestamp.indexOf(":", second + 1) === -1) {
			const minutes = Number.parseInt(timestamp.slice(first + 1), 10);
			rest = timestamp.slice(second + 1);
			seconds = seconds * 3600 + minutes * 60 + Number.parseInt(rest, 10);
		}
	}
	const dot = rest.indexOf(".");
	const nextDot = rest.indexOf(".", dot + 1);
	const ms = dot === -1 ? "" : rest.slice(dot + 1, nextDot === -1 ? undefined : nextDot);
	const millis = ms ? Number.parseInt(ms.padEnd(3, "0"), 10) : 0;
	return seconds + millis / 1000;
}

// -- Exports ------------------------------------------------------------------

export { parseTtmlTimestamp };
