//! One page out of several looks of it: light and dark, a phone and a wide window.
//!
//! The program renders a route once for each look. Looks whose elements are the same share one text, and their styles differ in media
//! queries. A look that is built of other elements (an app that shows a drawer on a phone and a sidebar on a desktop) stands in the page as
//! a second text, and the media query shows one of them.

use std::collections::BTreeMap;

use super::{
    css::{difference, text_of, NodeStyle, Style},
    page::{Piece, Rendered},
};

/// One look of a page. The first one of a page has no condition; the others exclude each other.
#[derive(Debug)]
pub struct Look {
    /// The condition of its media query: `(prefers-color-scheme: dark)`.
    pub media: String,
    pub page: Rendered,
}

/// The text and the style sheet of a page.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Sheet {
    pub body: String,
    pub css: String,
    /// How many texts the page holds: 1 when every look is built of the same elements.
    pub texts: usize,
}

/// `c0`, `c1`, ... `cz`, `c10`: the name of a class. No name of `base.css` begins with a `c`.
fn class_name(mut number: usize) -> String {
    static DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut digits = Vec::new();
    loop {
        digits.push(DIGITS[number % 36]);
        number /= 36;
        if number == 0 {
            break;
        }
    }
    digits.push(b'c');
    digits.reverse();
    String::from_utf8(digits).unwrap_or_default()
}

fn rule(css: &mut String, selector: &str, style: &Style) {
    if !style.is_empty() {
        css.push_str(&format!("{selector}{{{}}}\n", text_of(style)));
    }
}

/// The rules of one class: `first` for the look without a condition, or what `style` changes of it for another one.
fn rules(css: &mut String, class: &str, style: &NodeStyle, first: Option<&NodeStyle>) {
    let none = NodeStyle::default();
    let first = first.unwrap_or(&none);
    rule(css, &format!(".{class}"), &difference(&first.rest, &style.rest));
    for (state, declarations) in &style.states {
        if first.states.iter().any(|(name, have)| name == state && have == declarations) {
            continue;
        }
        rule(css, &format!(".{class}:{state}"), declarations);
    }
    // A state that the first look has and this one has not: the values at rest again.
    for (state, declarations) in &first.states {
        if !style.states.iter().any(|(name, _)| name == state) {
            let back: Style = declarations.keys().map(|name| (*name, style.rest.get(name).cloned().unwrap_or_else(|| "unset".to_string()))).collect();
            rule(css, &format!(".{class}:{state}"), &back);
        }
    }
}

fn same_elements(a: &Rendered, b: &Rendered) -> bool {
    a.pieces == b.pieces && a.styles.len() == b.styles.len()
}

/// Puts the looks of a page together.
#[must_use]
pub fn combine(looks: &[Look]) -> Sheet {
    let mut texts: Vec<Vec<usize>> = Vec::new();
    for (at, look) in looks.iter().enumerate() {
        match texts.iter_mut().find(|text| same_elements(&looks[text[0]].page, &look.page)) {
            Some(text) => text.push(at),
            None => texts.push(vec![at]),
        }
    }
    let mut sheet = Sheet { texts: texts.len(), ..Sheet::default() };
    // The rules of each look, by its number: the first has no condition.
    let mut css: Vec<String> = vec![String::new(); looks.len()];
    let mut classes: BTreeMap<(usize, Vec<&NodeStyle>), String> = BTreeMap::new();
    for (number, members) in texts.iter().enumerate() {
        let first = &looks[members[0]].page;
        let mut names: Vec<String> = Vec::with_capacity(first.styles.len());
        for element in 0..first.styles.len() {
            let key: Vec<&NodeStyle> = members.iter().map(|look| &looks[*look].page.styles[element]).collect();
            if key.iter().all(|style| **style == NodeStyle::default()) {
                names.push(String::new());
                continue;
            }
            let next = class_name(classes.len());
            let name = classes.entry((number, key.clone())).or_insert_with(|| {
                // The rules of a text that is hidden do no harm, so those of its first look have no condition.
                rules(&mut css[0], &next, key[0], None);
                for (look, style) in members.iter().zip(&key).skip(1) {
                    rules(&mut css[*look], &next, style, Some(key[0]));
                }
                next.clone()
            });
            names.push(name.clone());
        }
        let hidden = if number == 0 { "" } else { " az-v" };
        if texts.len() > 1 {
            sheet.body.push_str(&format!("<div class=\"az-t{hidden} az-t{number}\">"));
        }
        for piece in &first.pieces {
            match piece {
                Piece::Text(text) => sheet.body.push_str(text),
                Piece::Class(element) => {
                    if let Some(name) = names.get(*element).filter(|name| !name.is_empty()) {
                        sheet.body.push_str(&format!(" class=\"{name}\""));
                    }
                }
                // Two elements of a page cannot have one id: the text that is shown without a condition has it.
                Piece::Id(id) => {
                    if number == 0 {
                        sheet.body.push_str(&format!(" id=\"{id}\""));
                    }
                }
            }
        }
        if texts.len() > 1 {
            sheet.body.push_str("</div>");
            for look in members.iter().filter(|_| number > 0) {
                css[*look].push_str(&format!(".az .az-t{number}{{display:flow-root}}\n.az .az-t0{{display:none}}\n"));
            }
        }
    }
    // What covers the window belongs to the page, whichever of its texts is shown.
    for (at, look) in looks.iter().enumerate() {
        let canvas = if at == 0 { look.page.canvas.clone() } else { difference(&looks[0].page.canvas, &look.page.canvas) };
        rule(&mut css[at], "html", &canvas);
    }
    for (at, rules) in css.iter().enumerate().filter(|(_, rules)| !rules.is_empty()) {
        if at == 0 {
            sheet.css.push_str(rules);
        } else {
            sheet.css.push_str(&format!("@media {}{{\n{rules}}}\n", looks[at].media));
        }
    }
    sheet
}

/// The conditions of the looks of a page: the widths between `breaks` (sorted, in logical pixels), each light and dark. `width` is the one the
/// window opens with; the look with it comes first and has no condition. `modes` are the ones the app shows (`false` is light).
#[must_use]
pub fn looks_for(width: f32, breaks: &[f32], modes: &[bool]) -> Vec<(String, f32, bool)> {
    let breaks = most_telling(breaks);
    let mut spans: Vec<(Option<f32>, Option<f32>)> = Vec::new();
    let mut low = None;
    for edge in &breaks {
        spans.push((low, Some(*edge)));
        low = Some(*edge);
    }
    spans.push((low, None));
    let inside = |span: &(Option<f32>, Option<f32>)| span.0.map_or(true, |low| width > low) && span.1.map_or(true, |high| width <= high);
    let own = spans.iter().position(inside).unwrap_or(spans.len() - 1);
    let own = spans.remove(own);
    spans.insert(0, own);
    let mut looks = Vec::new();
    for (at, (low, high)) in spans.iter().enumerate() {
        let size = match (low, high) {
            _ if at == 0 => width,
            (None, Some(high)) => (high - 1.0).min(390.0).max(high * 0.75),
            (Some(low), Some(high)) => (low + high) / 2.0,
            (Some(low), None) => low + 1.0,
            (None, None) => width,
        };
        for dark in modes {
            let mut parts = Vec::new();
            if let Some(low) = low {
                parts.push(format!("(min-width: {:.2}px)", low + 0.02));
            }
            if let Some(high) = high {
                parts.push(format!("(max-width: {high:.2}px)"));
            }
            if modes.len() > 1 {
                parts.push(format!("(prefers-color-scheme: {})", if *dark { "dark" } else { "light" }));
            }
            let media = if parts.is_empty() { "all".to_string() } else { parts.join(" and ") };
            looks.push((media, size, *dark));
        }
    }
    looks
}

/// At most three of the widths at which the app changes, between a small phone and a wide window: the smallest, the largest and one between.
fn most_telling(breaks: &[f32]) -> Vec<f32> {
    let mut kept: Vec<f32> = breaks.iter().copied().filter(|edge| (280.0..=1920.0).contains(edge)).collect();
    kept.sort_by(f32::total_cmp);
    kept.dedup();
    if kept.len() > 3 {
        kept = vec![kept[0], kept[kept.len() / 2], kept[kept.len() - 1]];
    }
    kept
}
