// In preserveOrder mode fast-xml-parser emits one object per child (including text and whitespace).
// Element names lose namespace prefixes, while attributes sit under ":@".
type Attributes<Name extends string> = Partial<Record<Name, string>>;

// A line, background group or metadata text can contain raw text and recursively nested spans.
export interface SpanElement {
	"#text"?: string;
	span?: SpanElement[];
	":@"?: Attributes<"begin" | "end" | "role" | "explicit" | "obscene"> & {
		expression?: import("@braccato/types").LyricExpression;
	};
}

interface Paragraph {
	p: SpanElement[];
	":@"?: Attributes<"begin" | "end" | "key" | "agent">;
}

// Both translations and transliterations can carry `for` on non-text children.
interface MetadataText {
	text?: SpanElement[];
	":@"?: Attributes<"for">;
}

interface TranslationContainer {
	translation?: MetadataText[];
	":@"?: Attributes<"lang" | "for">;
}

export interface MetadataElement {
	[name: string]: unknown;
	agent?: unknown[];
	meta?: unknown[];
	translations?: TranslationContainer[];
	transliterations?: { transliteration?: MetadataText[] }[];
	songwriters?: { songwriter?: SpanElement[] }[];
	":@"?: Attributes<"type" | "id" | "lang" | "key" | "value">;
}

interface TtmlElement {
	head?: { metadata?: MetadataElement[] }[];
	body?: { div?: Paragraph[] }[];
	":@"?: Attributes<"lang" | "dur">;
}

export interface TtmlRootObject {
	tt: TtmlElement[];
	":@"?: Attributes<"lang">;
}

export type TtmlRoot = TtmlRootObject[];
