import type { Agent } from "../agent";
import type { LyricLine } from "../line";
import type { Part, PartSection } from "../part";
import type { DocPassthrough, Passthrough } from "../passthrough";
import { type XmlAttr, type XmlChild, escapeXmlAttribute } from "../xml-node";
import { COMPOSER_WRITTEN_PREFIXES, UNBOUND_NAMESPACE_PREFIX } from "./modelled";

// -- Types --------------------------------------------------------------------

interface KeptSources {
	passthrough?: DocPassthrough;
	parts: readonly Part[];
	agents: readonly Agent[];
	lines: readonly LyricLine[];
}

// -- Constants ----------------------------------------------------------------

// Prefixes every export declares, and the two XML reserves.
const DECLARED_PREFIXES: ReadonlySet<string> = new Set(["xml", "xmlns", ...COMPOSER_WRITTEN_PREFIXES]);

// Namespaces as the tools that own the prefixes declare them.
const KNOWN_NAMESPACES = new Map([
	["amll", "http://www.example.com/ns/amll"],
	["tts", "http://www.w3.org/ns/ttml#styling"],
]);

// Declarations on an element cover both its own name and all its descendants.
function withDeclared(scope: ReadonlySet<string>, attrs?: readonly XmlAttr[]): ReadonlySet<string> {
	let local: Set<string> | undefined;
	for (const [name] of attrs ?? []) {
		if (!name.startsWith("xmlns:")) continue;
		local ??= new Set(scope);
		local.add(name.slice(6));
	}
	return local ?? scope;
}

// -- Functions ----------------------------------------------------------------

// A prefix used outside its declaration takes the source namespace, the owning tool's, or a fallback.
function keptPrefixDeclarations({ passthrough, parts, agents, lines }: KeptSources): string {
	const root = withDeclared(DECLARED_PREFIXES, passthrough?.tt?.attrs);
	const used = new Set<string>();
	const sourceNamespaces = new Map<string, string>();

	function useName(name: string, scope: ReadonlySet<string>): void {
		const colon = name.indexOf(":");
		if (colon <= 0) return;
		const prefix = name.slice(0, colon);
		if (!scope.has(prefix)) used.add(prefix);
	}

	// Return the scope a line or background passes down to its syllables. Siblings keep their own scopes.
	function collect(kept: Passthrough | XmlChild | undefined, scope = root): ReadonlySet<string> {
		if (!kept || "text" in kept) return scope;
		const local = withDeclared(scope, kept.attrs);
		if ("name" in kept) useName(kept.name, local);
		for (const [name, value] of kept.attrs ?? []) {
			if (name.startsWith("xmlns:")) {
				const declared = name.slice(6);
				if (!sourceNamespaces.has(declared)) sourceNamespaces.set(declared, value);
			} else useName(name, local);
		}
		if ("children" in kept) {
			for (const child of kept.children) collect(child, local);
		} else {
			for (const element of kept.elements ?? []) collect(element, local);
			for (const child of kept.markup ?? []) collect(child, local);
		}
		return local;
	}

	function collectSections(sections: readonly PartSection[]): void {
		for (const section of sections) {
			collect(section.passthrough);
			if (section.sections) collectSections(section.sections);
		}
	}

	for (const each of Object.values(passthrough ?? {})) collect(each);
	collectSections(parts);
	for (const agent of agents) {
		collect(agent.passthrough);
		collect(agent.namePassthrough);
	}
	for (const line of lines) {
		const lineScope = line.passthrough ? collect(line.passthrough) : root;
		for (const track of line.tracks) {
			const trackScope = track.role === "bg" ? collect(track.passthrough, lineScope) : lineScope;
			for (const syllable of track.syllables) {
				if (syllable.passthrough) collect(syllable.passthrough, trackScope);
			}
		}
	}
	const namespaceOf = (prefix: string) =>
		sourceNamespaces.get(prefix) ?? KNOWN_NAMESPACES.get(prefix) ?? `${UNBOUND_NAMESPACE_PREFIX}${prefix}`;
	const rank = (prefix: string) => (sourceNamespaces.has(prefix) || KNOWN_NAMESPACES.has(prefix) ? 0 : 1);
	return [...used]
		.toSorted((a, b) => rank(a) - rank(b))
		.map((prefix) => ` xmlns:${prefix}="${escapeXmlAttribute(namespaceOf(prefix))}"`)
		.join("");
}

// -- Exports ------------------------------------------------------------------

export { keptPrefixDeclarations };
