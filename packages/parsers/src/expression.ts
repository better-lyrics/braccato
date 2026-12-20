import type { LyricPart } from "./types.js";

export const EXPRESSION_NS = "https://betterlyrics.org/ttml/expression/v1";
const channels = ["intensity", "pitch", "stretch", "emphasis"] as const;

function points(raw: string, pitch: boolean): [number, number][] | undefined {
	if (typeof raw !== "string" || raw.length > 2048) return;
	const entries = raw.trim().split(/\s+/);
	if (entries.length > 64) return;
	const result: [number, number][] = [];
	for (const entry of entries) {
		const pair = entry.split(":");
		if (pair.length === 1 && entries.length === 1) pair.unshift("0");
		if (pair.length !== 2 || !pair.every((v) => /^-?(?:\d+\.?\d*|\.\d+)$/.test(v))) return;
		const [t, v] = pair.map(Number);
		if (!(t >= 0 && t <= 1 && t > (result.at(-1)?.[0] ?? -1))) return;
		if (pitch ? Math.abs(v) > 24 : v < 0 || v > 1) return;
		result.push([t, v]);
	}
	return result;
}

// The ordinary parser strips namespaces. For documents with expression attributes,
// resolve the declared prefixes first, including nested rebindings on a span.
type Node = Record<string, unknown>;
export function normalizeExpressions(nodes: Node[], parent = new Map<string, string>()) {
	for (const node of nodes) {
		const attrs = node[":@"] as Record<string, string> | undefined;
		let scope = parent;
		if (attrs) {
			const normalized: Node = Object.create(null);
			for (const [key, value] of Object.entries(attrs)) {
				if (!key.startsWith("@_xmlns:")) continue;
				if (scope === parent) scope = new Map(parent);
				scope.set(key.slice(8), value);
			}
			const expression: NonNullable<LyricPart["expression"]> = {};
			for (const [key, value] of Object.entries(attrs)) {
				if (key === "@_xmlns" || key.startsWith("@_xmlns:")) continue;
				const colon = key.indexOf(":");
				const name = key.slice(colon < 0 ? 2 : colon + 1);
				if (colon >= 0 && scope.get(key.slice(2, colon)) === EXPRESSION_NS) {
					const channel = channels.find((c) => c === name);
					if (!channel) continue;
					const curve = points(value, channel === "pitch");
					if (curve) expression[channel] = curve;
				} else normalized[`@_${name}`] = value;
			}
			if (Object.keys(expression).length) normalized.expression = expression;
			node[":@"] = normalized;
		}
		for (const [key, children] of Object.entries(node)) {
			if (!Array.isArray(children)) continue;
			if (key.includes(":")) {
				const local = key.slice(key.indexOf(":") + 1);
				delete node[key];
				if (local !== "__proto__") node[local] = children;
			}
			normalizeExpressions(children, scope);
		}
	}
}
