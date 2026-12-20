//! Accessible web transcript. The typesetter supplies the boxes, never the reverse.
use crate::dom::{append, element, set_attr, text_node};
use crate::song::{Line, Song};
use crate::theme::Theme;
use std::cell::OnceCell;
use web_sys::{Document, Element, HtmlElement};

pub struct LineDom {
    pub element: HtmlElement,
}
pub struct LayoutDom {
    pub container: HtmlElement,
    pub lines: Vec<LineDom>,
    pub credits: Option<HtmlElement>,
    indices: OnceCell<js_sys::WeakMap>,
}

impl LayoutDom {
    pub fn new(container: HtmlElement, lines: Vec<LineDom>, credits: Option<HtmlElement>) -> Self {
        Self { container, lines, credits, indices: OnceCell::new() }
    }

    /// Index the actual nodes, including detached lines. A batch of translations
    /// changes the contents of those nodes, but only a new transcript can
    /// reorder or replace them. Plain playback never needs the map.
    pub fn line_index(&self, element: &Element) -> Option<usize> {
        let indices = self.indices.get_or_init(|| {
            let indices = js_sys::WeakMap::new();
            for (i, line) in self.lines.iter().enumerate() {
                indices.set(&line.element, &(i as u32).into());
            }
            indices
        });
        indices.get(element).as_f64().map(|i| i as usize)
    }
}
// -- Building --------------------------------------------

/// Builds the lines and credits into `container`. Everything already in it goes, unless
/// `keep_host`: then what is left (the host's, once the caller took its own lines out) stays after
/// the new lines.
pub fn build_dom(doc: &Document, container: &HtmlElement, song: &Song, theme: &Theme, keep_host: bool) -> LayoutDom {
    if !keep_host {
        // Not `innerHTML`: a page that enforces Trusted Types refuses a plain string there.
        while let Some(child) = container.first_child() {
            let _ = container.remove_child(&child);
        }
    }
    let first_host = container.first_child();
    let place = |node: &HtmlElement| {
        let _ = container.insert_before(node, first_host.as_ref());
    };
    mark_container(container, song);
    let lines = song
        .lines
        .iter()
        .enumerate()
        .map(|(index, line)| {
            let dom = fill_line(doc, element(doc, "div", ""), line, index, theme);
            place(&dom.element);
            dom
        })
        .collect();
    let credits = build_credits(doc, &theme.typography.credits_label, song);
    if let Some(credits) = &credits {
        place(credits);
    }
    LayoutDom::new(container.clone(), lines, credits)
}

/// What the host put in the credits, besides the renderer's own text.
pub fn host_children(credits: &HtmlElement) -> Vec<Element> {
    let children = credits.children();
    (0..children.length())
        .filter_map(|i| children.item(i))
        .filter(|el| !el.class_list().contains("blyrics-credits__text"))
        .collect()
}

/// The song-wide attributes on the container.
pub fn mark_container(container: &HtmlElement, song: &Song) {
    set_attr(container, "data-sync", song.sync.as_str());
    if song.no_lyrics {
        set_attr(container, "data-no-lyrics", "true");
    } else {
        let _ = container.remove_attribute("data-no-lyrics");
    }
}

/// The "Written by" paragraph after the last line, not yet placed in the container.
pub fn build_credits(doc: &Document, label: &str, song: &Song) -> Option<HtmlElement> {
    song.credits.as_ref().map(|names| {
        let p = element(doc, "p", "blyrics-credits");
        let span = element(doc, "span", "blyrics-credits__text");
        let label_span = element(doc, "span", "brs-plain");
        text_node(doc, &label_span, &format!("{label} "));
        append(&span, &label_span);
        let names_span = element(doc, "span", "blyrics-credits__names");
        set_attr(&names_span, "dir", "auto");
        text_node(doc, &names_span, names);
        append(&span, &names_span);
        append(&p, &span);
        p
    })
}

/// The attributes `fill_line` sets, which it takes off again before filling a line anew.
const LINE_ATTRIBUTES: &[&str] =
    &["dir", "data-line-number", "lang", "data-agent", "data-direction", "data-instrumental", "data-blank"];

/// Builds `line` into `el`, an element of its own or one a previous build of the line left, which
/// is emptied first: a line rebuilt in place stays the same element, so a host holding it keeps
/// a line that is still on the screen. The caller places it in the container.
pub fn fill_line(doc: &Document, el: HtmlElement, line: &Line, index: usize, _theme: &Theme) -> LineDom {
    while let Some(child) = el.first_child() {
        let _ = el.remove_child(&child);
    }
    for name in LINE_ATTRIBUTES {
        let _ = el.remove_attribute(name);
    }
    el.set_class_name("blyrics--line");
    set_attr(&el, "dir", "auto");
    set_attr(&el, "data-line-number", &index.to_string());
    if !line.lang.is_empty() {
        set_attr(&el, "lang", &line.lang);
    }
    if let Some(agent) = &line.agent {
        set_attr(&el, "data-agent", agent);
    }
    if line.rtl {
        el.class_list().add_1("blyrics-rtl").ok();
        set_attr(&el, "data-direction", "rtl");
    }

    if line.instrumental {
        el.class_list().add_1("blyrics--instrumental").ok();
        set_attr(&el, "data-instrumental", "true");
    }
    semantic_text(doc, &el, line);
    LineDom { element: el }
}
fn semantic_text(doc: &Document, el: &HtmlElement, line: &Line) {
    let mut text = line.rows.iter().map(|r| r.text.as_str()).collect::<Vec<_>>();
    if let Some(roman) = &line.romanization {
        text.push(roman);
    }
    el.set_text_content(Some(&text.join("\n")));
    if let Some((tr, lang)) = &line.translation {
        let span = element(doc, "span", "brs-translation");
        set_attr(&span, "dir", "auto");
        if !lang.is_empty() {
            set_attr(&span, "lang", lang);
        }
        text_node(doc, &span, &format!("\n{tr}"));
        append(el, &span);
    }
}
pub fn refresh_line(doc: &Document, dom: &mut LineDom, _before: &Line, line: &Line, _theme: &Theme) {
    if line.lang.is_empty() {
        let _ = dom.element.remove_attribute("lang");
    } else {
        set_attr(&dom.element, "lang", &line.lang);
    }
    semantic_text(doc, &dom.element, line);
}
