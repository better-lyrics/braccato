/** A reference to a top-level @keyframes rule. Unspecified duration follows the lyric clock. */
export interface LyricAnimation {
	name: string;
	durationMs?: number;
	delayMs?: number;
	staggerMs?: number;
	repeat?: number;
	alternate?: boolean;
	expression?: "intensity" | "emphasis" | "stretch";
}

const targets = ["line", "word", "syllable", "letter"] as const;
export type AnimationBindings = Partial<Record<(typeof targets)[number], readonly LyricAnimation[]>>;

function reference(clip: LyricAnimation): string {
	if (!/^[A-Za-z_][\w-]*$/.test(clip.name)) throw new Error("Invalid keyframe name");
	const parts = [clip.name];
	const time = (ms: number) => {
		if (!Number.isFinite(ms)) throw new Error("Invalid animation time");
		return `${String(ms)}ms`;
	};
	if (clip.expression !== undefined) {
		if (
			!["intensity", "emphasis", "stretch"].includes(clip.expression) ||
			clip.durationMs !== undefined ||
			clip.staggerMs !== undefined ||
			clip.delayMs !== undefined ||
			clip.repeat !== undefined ||
			clip.alternate
		)
			throw new Error("An expression supplies its own timing");
		return `${clip.name} expression(${clip.expression})`;
	}
	if (clip.durationMs !== undefined) {
		if (!(clip.durationMs > 0)) throw new Error("Duration must be positive");
		parts.push(time(clip.durationMs));
	}
	if (clip.delayMs !== undefined) {
		if (clip.durationMs === undefined) throw new Error("A delay needs an explicit duration");
		parts.push(time(clip.delayMs));
	}
	if (clip.staggerMs !== undefined) parts.push(`stagger(${time(clip.staggerMs)})`);
	if (clip.repeat !== undefined) {
		if (!Number.isInteger(clip.repeat) || clip.repeat < 1 || clip.repeat > 256)
			throw new Error("Repeat must be an integer between 1 and 256");
		parts.push(String(clip.repeat));
	}
	if (clip.alternate) parts.push("alternate");
	return parts.join(" ");
}

export function animationCss(bindings: AnimationBindings): string {
	const declarations: string[] = [];
	for (const target of targets) {
		const clips = bindings[target];
		if (!clips?.length) continue;
		if (clips.length > 16) throw new Error(`Too many animations on ${target}`);
		declarations.push(`--blyrics-${target}-animation: ${clips.map(reference).join(", ")};`);
	}
	return declarations.length ? `\n.blyrics-container {\n  ${declarations.join("\n  ")}\n}` : "";
}
