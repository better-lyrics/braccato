type Listener = () => void;

export interface FakeNode {
	nodeName: string;
	className: string;
	textContent: string;
	children: FakeNode[];
	readonly firstChild: FakeNode | null;
	parent: FakeNode | null;
	readonly parentNode: FakeNode | null;
	ownerDocument: FakeDocument;
	value: string;
	scrollTop: number;
	scrollLeft: number;
	clientHeight: number;
	clientTop: number;
	readonly clientLeft: number;
	/** Opt-in border box for resize entries; null means the node reports no size. */
	box: { width: number; height: number } | null;
	/** Classic scrollbars take this much from the content box; overlay scrollbars are 0. `both` is `scrollbar-gutter: stable both-edges`. */
	scrollbar: { vertical: number; horizontal: number; side: "left" | "right" | "both" };
	/** Absent unless a test installs it, like an engine without CSS Typed OM. */
	computedStyleMap?: () => { get(prop: string): { toString(): string } | undefined };
	getBoundingClientRect(): FakeRect;
	computed: Record<string, string>;
	listeners: Map<string, Set<Listener>>;
	classList: { add(name: string): void; remove(name: string): void; contains(name: string): boolean };
	style: { setProperty(prop: string, value: string): void; getPropertyValue(prop: string): string };
	replaceChildren(...nodes: FakeNode[]): void;
	append(...nodes: FakeNode[]): void;
	appendChild(child: FakeNode): FakeNode;
	before(...nodes: FakeNode[]): void;
	insertBefore(node: FakeNode, reference: FakeNode | null): FakeNode;
	remove(): void;
	data: string;
	replaceData(offset: number, count: number, value: string): void;
	setAttribute(name: string, value: string): void;
	getAttribute(name: string): string | null;
	removeAttribute(name: string): void;
	addEventListener(type: string, listener: Listener): void;
	removeEventListener(type: string, listener: Listener): void;
	dispatch(type: string): void;
}

export interface FakeRect {
	top: number;
	bottom: number;
	left: number;
	right: number;
	width: number;
	height: number;
}

export interface FakeRange {
	setStart(node: FakeNode, offset: number): void;
	setEnd(node: FakeNode, offset: number): void;
	selectNode(node: FakeNode): void;
	getBoundingClientRect(): FakeRect;
}

export interface FakeStaticRange {
	startContainer: FakeNode;
	startOffset: number;
	endContainer: FakeNode;
	endOffset: number;
}

export interface FakeResizeEntry {
	target: FakeNode;
	borderBoxSize: { inlineSize: number; blockSize: number }[];
	contentBoxSize: { inlineSize: number; blockSize: number }[];
}

export interface FakeResizeObserver {
	observed: FakeNode[];
	connected: boolean;
	/** Delivers a resize entry for every observed node, the way the browser does after layout. */
	callback: Listener;
	/** Delivers exactly these entries, for engines that report less than a full entry. */
	deliver(entries: Partial<FakeResizeEntry>[]): void;
}

export interface FakeWindow {
	observers: FakeResizeObserver[];
	getComputedStyle(el: FakeNode): { getPropertyValue(prop: string): string };
	ResizeObserver: new (
		callback: (entries: FakeResizeEntry[]) => void,
	) => { observe(el: FakeNode): void; disconnect(): void };
	requestAnimationFrame(callback: Listener): number;
	cancelAnimationFrame(id: number): void;
	setTimeout(callback: Listener, delay: number): number;
	clearTimeout(id: number): void;
	/** Runs every pending animation frame and timer. */
	flushFrames(): void;
	/** The CSS Custom Highlight API. A test deletes these to model an engine without it. */
	Highlight?: new () => Set<FakeStaticRange>;
	StaticRange?: new (init: FakeStaticRange) => FakeStaticRange;
	CSS?: { highlights: Map<string, Set<FakeStaticRange>> };
}

export interface FakeDocument {
	defaultView: FakeWindow;
	createElement(tag: string): FakeNode;
	createTextNode(text: string): FakeNode;
	createDocumentFragment(): FakeNode;
	createRange(): FakeRange;
	fonts: {
		listeners: Map<string, Set<Listener>>;
		addEventListener(type: string, listener: Listener): void;
		removeEventListener(type: string, listener: Listener): void;
	};
	/** Opt-in layout: every bh-line is one row of this height, so rows map to lines. */
	rowHeight: number;
	/** Opt-in wrapping: with a non-zero value, each bh-line wraps every this many characters, one row each. */
	charsPerRow: number;
	/** The clientHeight every bh-layer reports unless a test sets its own. */
	layerHeight: number;
}

export function createFakeDocument(): FakeDocument {
	const observers: FakeResizeObserver[] = [];
	const frames = new Map<number, Listener>();
	let frameId = 0;
	const view: FakeWindow = {
		observers,
		requestAnimationFrame(callback) {
			frames.set(++frameId, callback);
			return frameId;
		},
		cancelAnimationFrame(id) {
			frames.delete(id);
		},
		setTimeout(callback) {
			frames.set(++frameId, callback);
			return frameId;
		},
		clearTimeout(id) {
			frames.delete(id);
		},
		flushFrames() {
			for (let round = 0; frames.size > 0; round++) {
				if (round === 100) throw new Error("frames keep scheduling frames");
				const pending = [...frames.values()];
				frames.clear();
				for (const callback of pending) callback();
			}
		},
		getComputedStyle: (el) => ({ getPropertyValue: (prop) => el.computed[prop] ?? "" }),
		Highlight: class extends Set<FakeStaticRange> {},
		StaticRange: class {
			startContainer: FakeNode;
			startOffset: number;
			endContainer: FakeNode;
			endOffset: number;
			constructor(init: FakeStaticRange) {
				this.startContainer = init.startContainer;
				this.startOffset = init.startOffset;
				this.endContainer = init.endContainer;
				this.endOffset = init.endOffset;
			}
		},
		CSS: { highlights: new Map() },
		ResizeObserver: class {
			private record: FakeResizeObserver;
			constructor(callback: (entries: FakeResizeEntry[]) => void) {
				const record: FakeResizeObserver = {
					observed: [],
					connected: true,
					callback: () => callback(record.observed.map(resizeEntry)),
					deliver: (entries) => callback(entries as FakeResizeEntry[]),
				};
				this.record = record;
				observers.push(record);
			}
			observe(el: FakeNode) {
				this.record.observed.push(el);
			}
			disconnect() {
				this.record.connected = false;
			}
		},
	};
	const doc: FakeDocument = {
		defaultView: view,
		createElement: (tag) => node(tag.toUpperCase(), ""),
		createTextNode: (text) => node("#text", text),
		createDocumentFragment: () => node("#document-fragment", ""),
		createRange: () => {
			let start: FakeNode | null = null;
			let startOffset = 0;
			let endOffset = 0;
			return {
				setStart: (node, offset) => {
					start = node;
					startOffset = offset;
				},
				setEnd: (_node, offset) => {
					endOffset = offset;
				},
				selectNode: (node) => {
					start = node;
					startOffset = 0;
					endOffset = node.textContent.length;
				},
				getBoundingClientRect: () => (start ? layout(start, startOffset, endOffset) : rect(0, 0)),
			};
		},
		fonts: {
			listeners: new Map(),
			addEventListener(type, listener) {
				const set = this.listeners.get(type) ?? new Set();
				set.add(listener);
				this.listeners.set(type, set);
			},
			removeEventListener(type, listener) {
				this.listeners.get(type)?.delete(listener);
			},
		},
		rowHeight: 0,
		charsPerRow: 0,
		layerHeight: 0,
	};
	const px = (el: FakeNode, prop: string) => Number.parseFloat(el.computed[prop] ?? "") || 0;
	const resizeEntry = (target: FakeNode): FakeResizeEntry => {
		const { width, height } = target.box ?? { width: 0, height: 0 };
		const frame = (a: string, b: string) =>
			px(target, `padding-${a}`) +
			px(target, `padding-${b}`) +
			px(target, `border-${a}-width`) +
			px(target, `border-${b}-width`);
		return {
			target,
			borderBoxSize: [{ inlineSize: width, blockSize: height }],
			contentBoxSize: [
				{
					inlineSize:
						width - frame("left", "right") - target.scrollbar.vertical * (target.scrollbar.side === "both" ? 2 : 1),
					blockSize: height - frame("top", "bottom") - target.scrollbar.horizontal,
				},
			],
		};
	};
	const rect = (top: number, height: number): FakeRect => ({
		top,
		bottom: top + height,
		left: 0,
		right: 100,
		width: 100,
		height,
	});
	const rowsOf = (line: FakeNode) =>
		doc.charsPerRow ? Math.max(1, Math.ceil(line.textContent.length / doc.charsPerRow)) : 1;
	function layout(n: FakeNode, from = 0, to = n.textContent.length): FakeRect {
		if (!doc.rowHeight) return rect(0, 0);
		if (n.classList.contains("bh-layer")) return rect(0, n.clientHeight);
		let line: FakeNode | null = n;
		let child: FakeNode = n;
		while (line && !line.classList.contains("bh-line")) {
			child = line;
			line = line.parent;
		}
		if (!line?.parent) return rect(0, 0);
		const lines = line.parent.children;
		let row = 0;
		for (const previous of lines.slice(0, lines.indexOf(line))) row += rowsOf(previous);
		const top = (rows: number) => (row + rows) * doc.rowHeight - (line?.parent?.scrollTop ?? 0);
		if (n === line || !doc.charsPerRow) return rect(top(0), rowsOf(line) * doc.rowHeight);
		let offset = 0;
		for (const sibling of line.children) {
			if (sibling === child) break;
			offset += sibling.textContent.length;
		}
		const first = Math.floor((offset + from) / doc.charsPerRow);
		const last = Math.floor((offset + Math.max(from, to - 1)) / doc.charsPerRow);
		return rect(top(first), (last - first + 1) * doc.rowHeight);
	}
	function detach(child: FakeNode): void {
		if (!child.parent) return;
		const siblings = child.parent.children;
		const index = siblings.indexOf(child);
		if (index >= 0) siblings.splice(index, 1);
		child.parent = null;
	}
	function expand(nodes: FakeNode[]): FakeNode[] {
		return nodes.flatMap((node) => (node.nodeName === "#document-fragment" ? node.children.splice(0) : [node]));
	}
	function node(nodeName: string, text: string): FakeNode {
		let data = text;
		let height: number | undefined;
		const attributes = new Map<string, string>();
		const style = new Map<string, string>();
		const classes = () => n.className.split(/\s+/).filter(Boolean);
		const n: FakeNode = {
			nodeName,
			className: "",
			get textContent() {
				return nodeName === "#text" ? data : n.children.map((c) => c.textContent).join("");
			},
			set textContent(value: string) {
				if (nodeName === "#text") data = value;
				else n.replaceChildren(...(value ? [doc.createTextNode(value)] : []));
			},
			children: [],
			get firstChild() {
				return n.children[0] ?? null;
			},
			parent: null,
			get parentNode() {
				return n.parent;
			},
			ownerDocument: doc,
			value: "",
			scrollTop: 0,
			scrollLeft: 0,
			get clientHeight() {
				return height ?? (n.classList.contains("bh-layer") ? doc.layerHeight : 0);
			},
			set clientHeight(value: number) {
				height = value;
			},
			clientTop: 0,
			get clientLeft() {
				return Math.round(px(n, "border-left-width") + (n.scrollbar.side === "right" ? 0 : n.scrollbar.vertical));
			},
			box: null,
			scrollbar: { vertical: 0, horizontal: 0, side: "right" },
			getBoundingClientRect: () => layout(n),
			computed: {},
			listeners: new Map(),
			classList: {
				add: (name) => {
					if (!classes().includes(name)) n.className = [...classes(), name].join(" ");
				},
				remove: (name) => {
					n.className = classes()
						.filter((c) => c !== name)
						.join(" ");
				},
				contains: (name) => classes().includes(name),
			},
			style: {
				setProperty: (prop, value) => style.set(prop, value),
				getPropertyValue: (prop) => style.get(prop) ?? "",
			},
			replaceChildren(...nodes) {
				for (const child of n.children) child.parent = null;
				n.children = [];
				n.append(...nodes);
			},
			append(...nodes) {
				for (const child of expand(nodes)) {
					detach(child);
					child.parent = n;
					n.children.push(child);
				}
			},
			appendChild(child) {
				n.append(child);
				return child;
			},
			insertBefore(child, reference) {
				if (reference === null) return n.appendChild(child);
				reference.before(child);
				return child;
			},
			before(...nodes) {
				const parent = n.parent;
				if (!parent) return;
				for (const child of expand(nodes)) {
					detach(child);
					child.parent = parent;
					parent.children.splice(parent.children.indexOf(n), 0, child);
				}
			},
			remove() {
				detach(n);
			},
			get data() {
				return nodeName === "#text" ? data : "";
			},
			set data(value: string) {
				if (nodeName !== "#text") throw new Error("data needs a text node");
				data = value;
			},
			replaceData(offset, count, value) {
				if (nodeName !== "#text" || offset < 0 || offset > data.length) throw new Error("invalid text offset");
				data = data.slice(0, offset) + value + data.slice(offset + count);
			},
			setAttribute: (name, value) => attributes.set(name, value),
			getAttribute: (name) => attributes.get(name) ?? null,
			removeAttribute: (name) => attributes.delete(name),
			addEventListener(type, listener) {
				const set = n.listeners.get(type) ?? new Set();
				set.add(listener);
				n.listeners.set(type, set);
			},
			removeEventListener(type, listener) {
				n.listeners.get(type)?.delete(listener);
			},
			dispatch(type) {
				for (const listener of n.listeners.get(type) ?? []) listener();
			},
		};
		return n;
	}
	return doc;
}
