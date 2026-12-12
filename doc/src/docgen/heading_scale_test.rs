//! One heading scale: the h1, h2 and h3 of /ui take their size from the same rules as the product pages and the front page, and the
//! four ranks of a text (the guide, the docs of a product, the releases, the page of a tool, the widgets) are one scale on every page.
//! The same sheets hold three more contracts of the text pages, and their tests read them the same way: the jump to an anchor
//! (one height of the strip, one scroll padding), the masonry of the cards, and the code in a running text.
//!
//! The stylesheets the pages load (flora.css, and ui-landing.css on /ui and on the product pages with a picture or code) are
//! read as the browser reads them: the rules in order, the media queries that apply at a width, the most specific selector
//! wins, a later rule wins over an earlier one, and `var(--x)` is the value of `--x` on `:root` at that width.

pub(super) const FLORA: &str = include_str!("../../templates/flora.css");
pub(super) const LANDING: &str = include_str!("../../templates/ui-landing.css");
pub(super) const DOCS: &str = include_str!("../../templates/azul-docs.css");
pub(super) const GUIDE: &str = include_str!("../../templates/docs-guide.css");
pub(super) const PRODUCT: &str = include_str!("../../templates/docs-product.css");
pub(super) const RELEASE: &str = include_str!("../../templates/docs-release.css");
pub(super) const WIDGETS: &str = include_str!("../../templates/docs-widgets.css");
pub(super) const APPS: &str = include_str!("../../templates/apps.css");
pub(super) const STORAGE: &str = include_str!("../../storage_pages/storage-pages.css");

/// The width of the phone preset of the site.
pub(super) const PHONE: u32 = 412;
/// The widths a page is looked at: a small phone, the phone preset, a big phone, a tablet, the edge of the tablet, a laptop.
pub(super) const WIDTHS: [u32; 6] = [360, PHONE, 600, 768, 769, 1280];

pub(super) struct Rule {
    pub(super) media: Vec<String>,
    pub(super) selector: String,
    pub(super) body: String,
}

/// An element of the page, from the root down: its tag, its classes and its id.
#[derive(Clone)]
pub(super) struct El {
    tag: &'static str,
    classes: &'static [&'static str],
    id: &'static str,
}

pub(super) const fn el(tag: &'static str, classes: &'static [&'static str], id: &'static str) -> El {
    El { tag, classes, id }
}

/// The text of the first rule in `css` that starts with `selector`, from the selector to its `}`.
pub(super) fn rule_of<'a>(css: &'a str, selector: &str) -> &'a str {
    let at = css.find(selector).unwrap_or_else(|| panic!("no rule `{selector}`"));
    &css[at..at + css[at..].find('}').unwrap()]
}

/// The declarations of the rule of `css` that starts a line with `selector`, up to the closing brace
/// at the same indent: the rule of a media block is cut at the brace of its own.
pub(super) fn css_rule<'a>(css: &'a str, selector: &str) -> &'a str {
    let start = css
        .find(&format!("\n{selector} {{"))
        .unwrap_or_else(|| panic!("the stylesheet has no rule `{selector}`"))
        + 1;
    let indent = &selector[..selector.len() - selector.trim_start().len()];
    let end = css[start..].find(&format!("\n{indent}}}")).expect("the rule is never closed") + start;
    &css[start..end]
}

pub(super) fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(i) = rest.find("/*") {
        out.push_str(&rest[..i]);
        rest = match rest[i..].find("*/") {
            Some(j) => &rest[i + j + 2..],
            None => "",
        };
    }
    out.push_str(rest);
    out
}

/// The rules of a stylesheet with the `@media` queries around each. Other at-rules (font-face, keyframes, supports) are left out.
pub(super) fn rules_of(css: &str) -> Vec<Rule> {
    let css = strip_comments(css);
    let b = css.as_bytes();
    let (mut out, mut media): (Vec<Rule>, Vec<String>) = (Vec::new(), Vec::new());
    let (mut i, mut head) = (0, 0);
    let close = |from: usize| -> usize {
        let mut depth = 0;
        for (k, c) in b[from..].iter().enumerate() {
            match c {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        return from + k;
                    }
                }
                _ => {}
            }
        }
        b.len()
    };
    while i < b.len() {
        match b[i] {
            b';' => head = i + 1,
            b'}' => {
                media.pop();
                head = i + 1;
            }
            b'{' => {
                let h = css[head..i].trim().to_string();
                if h.starts_with("@media") {
                    media.push(h);
                    head = i + 1;
                } else {
                    let end = close(i);
                    if !h.starts_with('@') {
                        out.push(Rule { media: media.clone(), selector: h, body: css[i + 1..end].to_string() });
                    }
                    i = end;
                    head = end + 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    out
}

/// Whether the media queries hold at a width. A query about anything but the width (the color scheme, print) does not.
pub(super) fn applies(media: &[String], width: u32) -> bool {
    media.iter().all(|q| {
        q.trim_start_matches("@media").split("and").all(|part| {
            let part = part.trim().trim_start_matches('(').trim_end_matches(')');
            if part == "screen" || part == "all" {
                return true;
            }
            let Some((name, value)) = part.split_once(':') else { return false };
            let Some(px) = value.trim().strip_suffix("px").and_then(|v| v.parse::<u32>().ok()) else { return false };
            match name.trim() {
                "max-width" => width <= px,
                "min-width" => width >= px,
                _ => false,
            }
        })
    })
}

/// (tag, classes, ids) of a compound selector such as `h2.feature-title`; `None` for anything else (pseudo-classes, attributes).
fn compound(c: &str) -> Option<(String, Vec<String>, Vec<String>)> {
    let (mut tag, mut classes, mut ids) = (String::new(), Vec::new(), Vec::new());
    let mut cur = String::new();
    let mut kind = 't';
    for ch in c.chars().chain(std::iter::once('\0')) {
        if ch == '.' || ch == '#' || ch == '\0' {
            match kind {
                't' => tag = cur.clone(),
                '.' => classes.push(cur.clone()),
                _ => ids.push(cur.clone()),
            }
            cur.clear();
            kind = ch;
        } else if ch.is_alphanumeric() || ch == '-' || ch == '_' || ch == '*' {
            cur.push(ch);
        } else {
            return None;
        }
    }
    Some((tag, classes, ids))
}

pub(super) fn specificity(selector: &str) -> (usize, usize, usize) {
    let mut s = (0, 0, 0);
    for c in selector.replace('>', " ").split_whitespace() {
        if c == ":root" {
            s.1 += 1;
        } else if let Some((tag, classes, ids)) = compound(c) {
            s.0 += ids.len();
            s.1 += classes.len();
            s.2 += usize::from(!tag.is_empty() && tag != "*");
        }
    }
    s
}

/// Whether one selector (no commas) matches the last element of the chain.
pub(super) fn matches(selector: &str, chain: &[El]) -> bool {
    let spaced = selector.replace('>', " > ");
    let mut parts: Vec<(bool, String)> = Vec::new(); // (the combinator before it is `>`, the compound)
    let mut child = false;
    for t in spaced.split_whitespace() {
        if t == ">" {
            child = true;
        } else {
            parts.push((child, t.to_string()));
            child = false;
        }
    }
    fn one(c: &str, e: &El) -> bool {
        if c == ":root" {
            return e.tag == "html";
        }
        let Some((tag, classes, ids)) = compound(c) else { return false };
        (tag.is_empty() || tag == "*" || tag == e.tag) && classes.iter().all(|k| e.classes.contains(&k.as_str())) && ids.iter().all(|i| e.id == i)
    }
    fn walk(parts: &[(bool, String)], chain: &[El]) -> bool {
        let Some(((child, c), up)) = parts.split_last() else { return true };
        let Some((e, above)) = chain.split_last() else { return false };
        if !one(c, e) {
            return false;
        }
        if up.is_empty() {
            return true;
        }
        if *child {
            return walk(up, above);
        }
        (0..above.len()).rev().any(|k| walk(up, &above[..=k]))
    }
    !parts.is_empty() && walk(&parts, chain)
}

pub(super) fn split_list(selector: &str) -> Vec<&str> {
    let (mut out, mut depth, mut from) = (Vec::new(), 0, 0);
    for (i, c) in selector.char_indices() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            ',' if depth == 0 => {
                out.push(selector[from..i].trim());
                from = i + 1;
            }
            _ => {}
        }
    }
    out.push(selector[from..].trim());
    out
}

/// The value the cascade gives a property of an element at a width: the most specific selector, the later rule on a tie,
/// `!important` over everything. A `var(--x)` is resolved on `:root` at the same width.
pub(super) fn value(rules: &[Rule], chain: &[El], prop: &str, width: u32) -> Option<String> {
    let mut best: Option<((bool, (usize, usize, usize), usize), String)> = None;
    for (order, r) in rules.iter().enumerate().filter(|(_, r)| applies(&r.media, width)) {
        for sel in split_list(&r.selector).into_iter().filter(|s| matches(s, chain)) {
            for decl in r.body.split(';') {
                let Some((k, v)) = decl.split_once(':') else { continue };
                if k.trim() != prop {
                    continue;
                }
                let important = v.contains("!important");
                let v = v.replace("!important", "").trim().to_string();
                let key = (important, specificity(sel), order);
                if best.as_ref().map_or(true, |(b, _)| key >= *b) {
                    best = Some((key, v));
                }
            }
        }
    }
    let v = best?.1;
    match v.strip_prefix("var(").and_then(|r| r.strip_suffix(')')) {
        Some(name) => value(rules, &[el("html", &[], "")], name.trim(), width),
        None => Some(v),
    }
}

fn rules() -> Vec<Rule> {
    let mut all = rules_of(FLORA);
    all.extend(rules_of(LANDING));
    all
}

const HTML: El = el("html", &[], "");
const MAIN: El = el("main", &[], "");
const CONTAINER: El = el("div", &["container"], "");

fn ui(section: El, rest: &[El]) -> Vec<El> {
    let mut chain = vec![HTML, el("body", &["ui-landing"], ""), MAIN, section, CONTAINER];
    chain.extend_from_slice(rest);
    chain
}

fn product(section: El, rest: &[El]) -> Vec<El> {
    let mut chain = vec![HTML, el("body", &[], ""), MAIN, section, CONTAINER];
    chain.extend_from_slice(rest);
    chain
}

/// The headings of /ui and the same headings on a product page (and the front page, which has the same top band), as the
/// pages are built: docgen/product_page.rs for the product pages, doc/templates/index.template.html for /ui.
fn pairs() -> Vec<(&'static str, Vec<El>, Vec<El>)> {
    let hero_content = el("div", &["hero-content"], "");
    let grid = el("div", &["ui-example-grid"], "");
    let intro = el("div", &["feature-intro"], "");
    vec![
        (
            "h1 in the top band",
            ui(el("section", &["ui-hero"], ""), &[hero_content.clone(), el("h1", &[], "hero-heading")]),
            product(el("section", &["hero"], ""), &[hero_content.clone(), el("h1", &[], "hero-heading")]),
        ),
        (
            "the line under the h1",
            ui(el("section", &["ui-hero"], ""), &[hero_content.clone(), el("p", &["tagline"], "")]),
            product(el("section", &["hero"], ""), &[hero_content.clone(), el("p", &["hero-subtitle"], "")]),
        ),
        (
            "h2 of a block with a picture or code",
            ui(el("section", &["feature-section"], ""), &[grid.clone(), intro.clone(), el("h2", &["feature-title"], "")]),
            product(el("section", &["feature-section"], ""), &[grid.clone(), intro.clone(), el("h2", &["feature-title"], "")]),
        ),
        (
            "h2 of the GUI builder against the h2 of a block of a product page",
            ui(el("section", &["ui-builder"], "azbuilder"), &[el("div", &["ui-builder-grid"], ""), el("div", &["ui-builder-intro"], ""), el("h2", &[], "azbuilder-heading")]),
            product(el("section", &["feature-section"], ""), &[grid.clone(), intro.clone(), el("h2", &["feature-title"], "")]),
        ),
        (
            "h3 in a block",
            ui(el("section", &["feature-section"], ""), &[grid.clone(), intro.clone(), el("h3", &[], "")]),
            product(el("section", &["feature-section"], ""), &[grid.clone(), intro.clone(), el("h3", &[], "")]),
        ),
        (
            "h2 of the closing band",
            ui(el("section", &["cta-band"], ""), &[el("h2", &[], "cta-band-heading")]),
            product(el("section", &["cta-band"], ""), &[el("h2", &[], "cta-band-heading")]),
        ),
    ]
}

#[test]
fn the_headings_of_ui_have_the_size_of_the_product_pages_at_every_width() {
    let rules = rules();
    for (what, ui_chain, page_chain) in pairs() {
        for width in WIDTHS {
            let a = value(&rules, &ui_chain, "font-size", width);
            let b = value(&rules, &page_chain, "font-size", width);
            assert_eq!(a, b, "{what} at {width} px: /ui has {a:?}, a product page has {b:?}");
        }
    }
}

#[test]
fn the_sizes_of_the_headings_on_the_phone_preset() {
    let rules = rules();
    let sizes: Vec<(&str, Option<String>)> =
        pairs().into_iter().map(|(what, ui_chain, _)| (what, value(&rules, &ui_chain, "font-size", PHONE))).collect();
    let get = |what: &str| sizes.iter().find(|(w, _)| *w == what).unwrap().1.clone();
    assert_eq!(get("h1 in the top band").as_deref(), Some("36.4px"));
    assert_eq!(get("the line under the h1").as_deref(), Some("17px"));
    assert_eq!(get("h2 of a block with a picture or code").as_deref(), Some("18.2px"));
    assert_eq!(get("h2 of the GUI builder against the h2 of a block of a product page").as_deref(), Some("18.2px"));
}

#[test]
fn ui_landing_states_no_size_of_its_own_for_a_heading() {
    for r in rules_of(LANDING) {
        for sel in split_list(&r.selector) {
            let names_heading = sel
                .split(|c: char| !(c.is_alphanumeric() || c == '-'))
                .any(|w| matches!(w, "h1" | "h2" | "h3" | "h4" | "h5" | "h6"));
            if !names_heading {
                continue;
            }
            for decl in r.body.split(';') {
                if let Some((k, v)) = decl.split_once(':') {
                    assert!(
                        k.trim() != "font-size" || v.trim().starts_with("var(--fl-"),
                        "ui-landing.css sets {sel} to {} ({:?}): a heading takes its size from the scale of flora.css",
                        v.trim(),
                        r.media
                    );
                }
            }
        }
    }
}

#[test]
fn the_scale_is_written_once_in_the_root_and_once_for_each_smaller_screen() {
    let rules = rules_of(FLORA);
    for token in ["--fl-h1", "--fl-h2", "--fl-sub"] {
        let places: Vec<&Rule> = rules
            .iter()
            .filter(|r| r.selector == ":root" && r.body.split(';').any(|d| d.trim_start().starts_with(&format!("{token}:"))))
            .collect();
        assert!(!places.is_empty(), "{token} is not on :root");
        for p in &places {
            assert!(p.media.iter().all(|m| m.contains("max-width")), "{token} is set under {:?}", p.media);
        }
    }
    // the sizes of the top band are not stated again anywhere else in flora.css
    for r in &rules {
        for sel in split_list(&r.selector) {
            if matches!(sel, ".hero h1" | ".ui-hero h1" | ".hero-subtitle") {
                for decl in r.body.split(';') {
                    if let Some((k, v)) = decl.split_once(':') {
                        assert!(k.trim() != "font-size" || v.trim().starts_with("var(--fl-"), "{sel} sets its own size {}", v.trim());
                    }
                }
            }
        }
    }
}


// ======================================================================================================================
// The four ranks of a text
// ======================================================================================================================

/// A length in px. `v` is a value of the sheets: `29.9px`, `1.7em` (of `em`, the font size of the element), `var(--x)`, `calc(..)`
/// with `+ - * /`, and plain numbers.
fn length(rules: &[Rule], v: &str, width: u32, em: f64) -> Option<f64> {
    let mut c = Calc { s: v.trim(), i: 0, rules, width, em };
    let out = c.expr()?;
    c.ws();
    (c.i == c.s.len()).then_some(out)
}

struct Calc<'a> {
    s: &'a str,
    i: usize,
    rules: &'a [Rule],
    width: u32,
    em: f64,
}

/// The index of the `)` that closes the `(` before `r` (`r` starts after it).
fn closing(r: &str) -> Option<usize> {
    let mut depth = 1;
    for (i, c) in r.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

impl Calc<'_> {
    fn ws(&mut self) {
        while self.s[self.i..].starts_with(' ') {
            self.i += 1;
        }
    }
    fn expr(&mut self) -> Option<f64> {
        let mut v = self.term()?;
        loop {
            self.ws();
            let rest = &self.s[self.i..];
            if rest.starts_with('+') {
                self.i += 1;
                v += self.term()?;
            } else if rest.starts_with('-') {
                self.i += 1;
                v -= self.term()?;
            } else {
                return Some(v);
            }
        }
    }
    fn term(&mut self) -> Option<f64> {
        let mut v = self.factor()?;
        loop {
            self.ws();
            let rest = &self.s[self.i..];
            if rest.starts_with('*') {
                self.i += 1;
                v *= self.factor()?;
            } else if rest.starts_with('/') {
                self.i += 1;
                v /= self.factor()?;
            } else {
                return Some(v);
            }
        }
    }
    fn factor(&mut self) -> Option<f64> {
        self.ws();
        let rest = &self.s[self.i..];
        if let Some(r) = rest.strip_prefix("var(") {
            let end = closing(r)?;
            let inner = &r[..end];
            self.i += 4 + end + 1;
            let (name, fallback) = match inner.split_once(',') {
                Some((n, f)) => (n.trim(), Some(f.trim())),
                None => (inner.trim(), None),
            };
            let resolved = value(self.rules, &[el("html", &[], "")], name, self.width);
            let text = resolved.or_else(|| fallback.map(str::to_string))?;
            return length(self.rules, &text, self.width, self.em);
        }
        for open in ["calc(", "("] {
            if let Some(r) = rest.strip_prefix(open) {
                let end = closing(r)?;
                let inner = &r[..end];
                self.i += open.len() + end + 1;
                return length(self.rules, inner, self.width, self.em);
            }
        }
        let n = rest.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-')).unwrap_or(rest.len());
        let num: f64 = rest[..n].parse().ok()?;
        let unit_len = rest[n..].find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(rest.len() - n);
        let unit = &rest[n..n + unit_len];
        self.i += n + unit_len;
        Some(match unit {
            "" | "px" => num,
            "em" => num * self.em,
            "rem" => num * 20.0,
            "pt" => num * 4.0 / 3.0,
            _ => return None,
        })
    }
}

/// The font size of the last element of the chain in px: each element takes the value of the cascade (`em` is the size of its parent),
/// and a heading that no rule sizes takes the size of the browser (h1 2em, h2 1.5em, h3 1.17em, h4 1em).
fn font_px(rules: &[Rule], chain: &[El], width: u32) -> f64 {
    let mut size = 16.0;
    for k in 1..=chain.len() {
        match value(rules, &chain[..k], "font-size", width) {
            Some(v) => size = length(rules, &v, width, size).unwrap_or(size),
            None => {
                size *= match chain[k - 1].tag {
                    "h1" => 2.0,
                    "h2" => 1.5,
                    "h3" => 1.17,
                    "h5" => 0.83,
                    "h6" => 0.67,
                    _ => 1.0,
                }
            }
        }
    }
    size
}

/// The values of a shorthand (`0 0 var(--x, 24px)`): split at the spaces that are outside of every parenthesis.
fn split_values(v: &str) -> Vec<String> {
    let (mut out, mut depth, mut cur) = (Vec::new(), 0, String::new());
    for c in v.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        if c.is_whitespace() && depth == 0 {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(c);
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// The margin of one side of the last element of the chain in px, from `margin` or `margin-<side>`.
fn margin_px(rules: &[Rule], chain: &[El], side: &str, width: u32) -> Option<f64> {
    let em = font_px(rules, chain, width);
    let own = format!("margin-{side}");
    let mut best: Option<((bool, (usize, usize, usize), usize), String)> = None;
    for (order, r) in rules.iter().enumerate().filter(|(_, r)| applies(&r.media, width)) {
        for sel in split_list(&r.selector).into_iter().filter(|s| matches(s, chain)) {
            for decl in r.body.split(';') {
                let Some((k, v)) = decl.split_once(':') else { continue };
                let k = k.trim();
                let important = v.contains("!important");
                let v = v.replace("!important", "").trim().to_string();
                let picked = if k == own {
                    Some(v)
                } else if k == "margin" {
                    let p = split_values(&v);
                    let at = match (p.len(), side) {
                        (1, _) | (2, _) | (3, "top") | (4, "top") => 0,
                        (3, _) | (4, _) => 2,
                        _ => continue,
                    };
                    Some(p[at].clone())
                } else {
                    None
                };
                if let Some(v) = picked {
                    let key = (important, specificity(sel), order);
                    if best.as_ref().map_or(true, |(b, _)| key >= *b) {
                        best = Some((key, v));
                    }
                }
            }
        }
    }
    length(rules, &best?.1, width, em)
}

fn sheets(list: &[&str]) -> Vec<Rule> {
    list.iter().flat_map(|css| rules_of(css)).collect()
}

/// A kind of page that reads as a text, with the chain of elements down to the box that holds its headings.
struct Family {
    name: &'static str,
    rules: Vec<Rule>,
    /// from the root down to the box of the text
    body: Vec<El>,
    /// the chain of the title of the page
    title: Vec<El>,
    /// the classes of the h2 and the h3 of the page (the widgets name theirs)
    h2: &'static [&'static str],
    h3: &'static [&'static str],
    has_h4: bool,
}

impl Family {
    fn heading(&self, tag: &'static str) -> Vec<El> {
        let classes: &'static [&'static str] = match tag {
            "h2" => self.h2,
            "h3" => self.h3,
            _ => &[],
        };
        let mut chain = self.body.clone();
        chain.push(el(tag, classes, ""));
        chain
    }
    fn prose(&self) -> Vec<El> {
        let mut chain = self.body.clone();
        chain.push(el("p", &[], ""));
        chain
    }
}

fn docs_chain(extra: &[El]) -> Vec<El> {
    let mut chain = vec![HTML, el("body", &["docs"], ""), MAIN, el("section", &["docs-body"], ""), CONTAINER];
    chain.extend_from_slice(extra);
    chain
}

fn docs_title() -> Vec<El> {
    vec![HTML, el("body", &["docs"], ""), MAIN, el("section", &["docs-hero"], ""), CONTAINER, el("h1", &[], "")]
}

fn band_title() -> Vec<El> {
    vec![HTML, el("body", &[], ""), MAIN, el("section", &["hero"], ""), CONTAINER, el("div", &["hero-content"], ""), el("h1", &[], "hero-heading")]
}

fn app_chain(extra: &[El]) -> Vec<El> {
    let mut chain = vec![HTML, el("body", &[], ""), MAIN, el("section", &["app-section"], ""), CONTAINER];
    chain.extend_from_slice(extra);
    chain
}

fn family(
    name: &'static str,
    sheets_: &[&str],
    body: Vec<El>,
    title: Vec<El>,
    h2: &'static [&'static str],
    h3: &'static [&'static str],
    has_h4: bool,
) -> Family {
    Family { name, rules: sheets(sheets_), body, title, h2, h3, has_h4 }
}

fn families() -> Vec<Family> {
    let docs_sheets = [FLORA, DOCS, GUIDE, PRODUCT, RELEASE];
    let docs_content = el("div", &["docs-content"], "");
    let pd_content = el("div", &["docs-content", "pd-content"], "");
    let f = family;
    vec![
        f("a chapter of the guide", &docs_sheets, docs_chain(&[el("div", &["docs-layout"], ""), docs_content.clone()]), docs_title(), &[], &[], true),
        f("the release page of the framework", &docs_sheets, docs_chain(&[el("div", &["docs-layout"], ""), docs_content.clone(), el("div", &[], "releasenotes")]), docs_title(), &[], &[], true),
        f("the docs of an app, in sections", &docs_sheets, docs_chain(&[el("div", &["pd-layout"], ""), pd_content.clone(), el("section", &["pd-section"], "")]), docs_title(), &[], &[], true),
        f("the docs of an app, in one text", &docs_sheets, docs_chain(&[pd_content.clone(), el("div", &["app-copy", "app-docs"], "")]), docs_title(), &[], &[], true),
        f(
            "the docs of the Storage Server and the Sync SDK",
            &[FLORA, DOCS, PRODUCT, STORAGE],
            docs_chain(&[el("div", &["pd-layout"], ""), pd_content.clone(), el("section", &["pd-section"], "")]),
            docs_title(),
            &[],
            &[],
            true,
        ),
        f("the releases of an app", &[FLORA, APPS], app_chain(&[el("section", &["app-copy", "app-release"], "")]), band_title(), &[], &[], true),
        f("the page of a tool", &[FLORA, LANDING, APPS], app_chain(&[el("div", &["app-copy"], "")]), band_title(), &[], &[], true),
        f(
            "the widgets",
            &[FLORA, DOCS, WIDGETS],
            docs_chain(&[el("div", &["wg-layout"], ""), el("div", &["wg-sections"], "wg"), el("section", &["wg-group"], "")]),
            docs_title(),
            &["wg-group-title"],
            &["wg-event-group"],
            false,
        ),
    ]
}

#[test]
fn the_four_ranks_of_a_text_fall_from_h1_to_h4_and_none_is_smaller_than_the_prose() {
    for f in families() {
        for width in WIDTHS {
            let size = |chain: &[El]| font_px(&f.rules, chain, width);
            let (h1, h2, h3) = (size(&f.title), size(&f.heading("h2")), size(&f.heading("h3")));
            let prose = size(&f.prose());
            assert!(h1 > h2 && h2 > h3, "{} at {width} px: h1 {h1}, h2 {h2}, h3 {h3} must fall", f.name);
            assert!(h3 > prose, "{} at {width} px: h3 {h3} is not larger than the prose {prose}", f.name);
            if f.has_h4 {
                let h4 = size(&f.heading("h4"));
                assert!(h3 > h4, "{} at {width} px: h3 {h3} is not larger than h4 {h4}", f.name);
                assert!(h4 >= prose, "{} at {width} px: h4 {h4} is smaller than the prose {prose}", f.name);
            }
        }
    }
}

#[test]
fn every_page_of_a_text_has_the_same_ranks_at_every_width() {
    let all = families();
    for width in WIDTHS {
        let h1 = font_px(&all[0].rules, &all[0].title, width);
        let sizes = |f: &Family| (font_px(&f.rules, &f.heading("h2"), width), font_px(&f.rules, &f.heading("h3"), width));
        let first = sizes(&all[0]);
        for f in &all {
            assert_eq!(font_px(&f.rules, &f.title, width), h1, "{} at {width} px: the title", f.name);
            assert_eq!(sizes(f), first, "{} at {width} px: h2 and h3", f.name);
            if f.has_h4 {
                assert_eq!(font_px(&f.rules, &f.heading("h4"), width), font_px(&all[0].rules, &all[0].heading("h4"), width), "{} at {width} px: h4", f.name);
            }
        }
        // the title of a page of text is the title of the band: one size for the h1 of every page
        let band = font_px(&all[5].rules, &band_title(), width);
        assert_eq!(h1, band, "the title of a text page and the title of the band at {width} px");
    }
}

#[test]
fn a_heading_has_more_room_above_than_below_on_every_page_of_a_text() {
    for f in families() {
        for width in WIDTHS {
            for tag in ["h2", "h3", "h4"] {
                if tag == "h4" && !f.has_h4 {
                    continue;
                }
                let chain = f.heading(tag);
                let above = margin_px(&f.rules, &chain, "top", width).unwrap_or(0.0);
                let below = margin_px(&f.rules, &chain, "bottom", width).unwrap_or(0.0);
                assert!(above > below, "{} at {width} px: a {tag} has {above} px above and {below} px below", f.name);
                assert!(above >= 20.0, "{} at {width} px: a {tag} has only {above} px above", f.name);
            }
        }
    }
}

#[test]
fn the_ranks_differ_in_case_and_in_ink_not_in_weight() {
    for f in families().into_iter().filter(|f| f.has_h4) {
        let style = |tag: &'static str| {
            let chain = f.heading(tag);
            let get = |prop: &str| value(&f.rules, &chain, prop, 1280).unwrap_or_default();
            (get("text-transform"), get("font-variant-caps"), get("color"))
        };
        let (a, b, c) = (style("h2"), style("h3"), style("h4"));
        assert_ne!((&a.0, &a.1), (&b.0, &b.1), "{}: h2 and h3 are set the same", f.name);
        assert_ne!((&b.0, &b.1), (&c.0, &c.1), "{}: h3 and h4 are set the same", f.name);
        assert_ne!((&a.0, &a.1), (&c.0, &c.1), "{}: h2 and h4 are set the same", f.name);
        assert_eq!(a.0, "uppercase", "{}: h2 is in capitals", f.name);
        assert_eq!(b.1, "small-caps", "{}: h3 is in small capitals", f.name);
        assert_eq!(c.1, "all-small-caps", "{}: h4 is in small capitals only", f.name);
        assert_ne!(a.2, c.2, "{}: h4 has the soft ink", f.name);
    }
    // Calmet has one weight: the sheet forces 400, so a rank cannot be told by a weight
    assert!(strip_comments(FLORA).contains("font-weight: 400 !important"));
}

#[test]
fn the_ranks_are_set_once_on_the_root_and_once_more_for_the_phone() {
    let rules = rules_of(FLORA);
    for token in ["--fl-t1", "--fl-t2", "--fl-t3", "--fl-t4", "--fl-prose"] {
        let places: Vec<&Rule> = rules
            .iter()
            .filter(|r| r.selector == ":root" && r.body.split(';').any(|d| d.trim_start().starts_with(&format!("{token}:"))))
            .collect();
        let plain = places.iter().filter(|r| r.media.is_empty()).count();
        assert_eq!(plain, 1, "{token} is on :root {plain} times outside a media query");
        for p in places.iter().filter(|r| !r.media.is_empty()) {
            assert!(p.media.iter().all(|m| m.contains("max-width")), "{token} is set under {:?}", p.media);
            assert!(matches!(token, "--fl-t2" | "--fl-t3"), "{token} changes on a phone: only h2 and h3 do");
        }
    }
    // the title is the title of the band, and the lowest rank is the size of the prose
    let value_of = |name: &str| value(&rules, &[el("html", &[], "")], name, 1280).unwrap();
    assert_eq!(value_of("--fl-t1"), value_of("--fl-h1"));
    assert_eq!(value_of("--fl-t4"), value_of("--fl-prose"));
    let prose = font_px(&sheets(&[FLORA, DOCS]), &[HTML, el("body", &["docs"], ""), MAIN, el("div", &["docs-content"], ""), el("p", &[], "")], 1280);
    assert!((prose - 20.8).abs() < 1e-9, "the prose of a text is {prose} px");
}

#[test]
fn no_other_sheet_gives_a_heading_of_a_text_a_size_of_its_own() {
    // The sizes are the rules of flora.css, "THE HEADINGS OF A TEXT". A heading of a text in another sheet takes `var(--fl-t..)`.
    // What stays outside are components: the title of a card, of a tile, of an index entry, of the listing of the API.
    const COMPONENTS: [&str; 14] = [
        "guide-card", "docs-list-item", "guide-link-lead", "feature-title", "#api", "api-jump", "docs-card", "fl-notify-inline", "app-feature-text",
        "suite-title", "app-card", "feature-card", "sdk-", "wg-head",
    ];
    for (name, css) in [("azul-docs.css", DOCS), ("docs-guide.css", GUIDE), ("docs-product.css", PRODUCT), ("docs-release.css", RELEASE), ("docs-widgets.css", WIDGETS), ("apps.css", APPS), ("storage-pages.css", STORAGE)] {
        for r in rules_of(css) {
            if r.media.iter().any(|m| m.contains("print")) {
                continue; // the sheet of the paper is in pt and has its own scale
            }
            for sel in split_list(&r.selector) {
                let last = sel.split(|c: char| c.is_whitespace() || c == '>').filter(|t| !t.is_empty()).last().unwrap_or("");
                let heading = last.starts_with("h1") || last.starts_with("h2") || last.starts_with("h3") || last.starts_with("h4") || last.contains("wg-group-title") || last.contains("wg-event-group");
                if !heading || COMPONENTS.iter().any(|c| sel.contains(c)) || sel.contains(":first-child") {
                    continue;
                }
                for decl in r.body.split(';') {
                    if let Some((k, v)) = decl.split_once(':') {
                        assert!(
                            k.trim() != "font-size" || v.trim().starts_with("var(--fl-t"),
                            "{name}: {sel} sets its own size {} ({:?})",
                            v.trim(),
                            r.media
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn the_lists_of_a_text_hang_the_same_on_every_page() {
    for f in families().into_iter().filter(|f| f.name != "the widgets") {
        for width in [PHONE, 1280] {
            let mut ul = f.body.clone();
            ul.push(el("ul", &[], ""));
            let mut li = ul.clone();
            li.push(el("li", &[], ""));
            assert_eq!(value(&f.rules, &ul, "padding-left", width).as_deref(), Some("28px"), "{} at {width} px", f.name);
            assert_eq!(value(&f.rules, &li, "margin-bottom", width).as_deref(), Some("0.3em"), "{} at {width} px", f.name);
            assert_eq!(margin_px(&f.rules, &ul, "bottom", width), Some(20.0), "{} at {width} px: room under a list", f.name);
        }
    }
}

#[test]
fn the_release_notes_of_an_app_have_a_hierarchy_room_and_a_hanging_indent() {
    // The page of `/apps/<app>/releases`: the version and its date (h2), the sentence under it, then a month (h3) with its bullets (ul).
    let all = families();
    let (releases, docs) = (&all[5], &all[0]);
    assert_eq!(releases.name, "the releases of an app");
    for width in WIDTHS {
        let size = |tag: &'static str| font_px(&releases.rules, &releases.heading(tag), width);
        let (version, month, text) = (size("h2"), size("h3"), font_px(&releases.rules, &releases.prose(), width));
        assert!(version > month && month > text, "at {width} px the version is {version}, the month {month}, the text {text}");
        let above_month = margin_px(&releases.rules, &releases.heading("h3"), "top", width).unwrap();
        let below_text = margin_px(&releases.rules, &releases.prose(), "bottom", width).unwrap();
        assert!(above_month >= 24.0 && above_month > below_text, "at {width} px the month has {above_month} px above, the sentence {below_text} px below");
        let above_version = margin_px(&releases.rules, &releases.heading("h2"), "top", width).unwrap();
        assert!(above_version > above_month, "at {width} px the version has {above_version} px above, a month {above_month}");
        // the date stands on the line of the version, with room before it
        let date = {
            let mut c = releases.body.clone();
            c.push(el("h2", &["app-release-head"], ""));
            c.push(el("time", &["app-release-date"], ""));
            c
        };
        let gap = margin_px(&releases.rules, &date, "left", width).unwrap();
        assert!(gap > 0.0, "the date of a release has room before it");
        // the bullets hang by the indent of the lists of the guide
        let mut ul = releases.body.clone();
        ul.push(el("ul", &[], ""));
        let mut docs_ul = docs.body.clone();
        docs_ul.push(el("ul", &[], ""));
        assert_eq!(value(&releases.rules, &ul, "padding-left", width), value(&docs.rules, &docs_ul, "padding-left", width));
    }
}

#[test]
fn the_notes_of_a_release_are_set_in_by_one_and_a_half_em_at_every_width_and_the_lists_keep_their_markers() {
    let all = families();
    let releases = &all[5];
    assert_eq!(releases.name, "the releases of an app");
    // one rule, in no media query: the notes are set in the same on a phone and on a laptop
    let own: Vec<&Rule> = releases.rules.iter().filter(|r| r.selector.contains("app-release-notes")).collect();
    assert_eq!(own.len(), 1, "one rule sets the notes of a release");
    assert!(own[0].media.is_empty(), "the indent of the notes is the same at every width: {:?}", own[0].media);
    for width in WIDTHS {
        let mut notes = releases.body.clone();
        notes.push(el("div", &["app-release-notes"], ""));
        let em = font_px(&releases.rules, &notes, width);
        let indent = margin_px(&releases.rules, &notes, "left", width).expect("the notes have an indent");
        assert!((indent - 1.5 * em).abs() < 0.01, "at {width} px the notes are set in by {indent} px, 1.5 em is {}", 1.5 * em);
        // the line with the version and the date stands at the left edge
        let mut head = releases.body.clone();
        head.push(el("h2", &["app-release-head"], ""));
        assert!(
            matches!(value(&releases.rules, &head, "margin-left", width).as_deref(), None | Some("0")),
            "at {width} px the heading line is not set in"
        );
        // a list in the notes keeps the padding that holds its markers, and no rule takes the markers away
        let mut ul = notes.clone();
        ul.push(el("ul", &[], ""));
        let pad = value(&releases.rules, &ul, "padding-left", width).expect("a list has a padding");
        assert!(pad.trim_end_matches("px").parse::<f64>().is_ok_and(|n| n > 0.0), "at {width} px a list has the padding {pad}");
        for prop in ["list-style", "list-style-type"] {
            let found = value(&releases.rules, &ul, prop, width);
            assert!(!matches!(found.as_deref(), Some(v) if v.starts_with("none")), "at {width} px {prop} of a list is {found:?}");
        }
        // the date is a word of the heading line, not a block of its own
        let mut date = head.clone();
        date.push(el("time", &["app-release-date"], ""));
        for prop in ["display", "float", "position"] {
            let found = value(&releases.rules, &date, prop, width);
            assert!(matches!(found.as_deref(), None | Some("inline")), "at {width} px {prop} of the date is {found:?}");
        }
    }
}

// ======================================================================================================================
// The jump to an anchor: one height of the strip, one scroll padding, no offset of an element's own
// ======================================================================================================================

const ALL_SHEETS: [(&str, &str); 11] = [
    ("flora.css", FLORA),
    ("azul-docs.css", DOCS),
    ("docs-guide.css", GUIDE),
    ("docs-product.css", PRODUCT),
    ("docs-release.css", RELEASE),
    ("docs-widgets.css", WIDGETS),
    ("docs-api.css", include_str!("../../templates/docs-api.css")),
    ("ui-landing.css", LANDING),
    ("apps.css", APPS),
    ("storage-pages.css", STORAGE),
    ("notify.css", include_str!("../../templates/notify.css")),
];

#[test]
fn the_strip_has_one_height_at_every_width_and_the_scroll_padding_is_that_height_and_a_gap() {
    let rules = sheets(&[FLORA]);
    let navbar = [HTML, el("body", &[], ""), el("nav", &["navbar"], ""), el("div", &["container"], "")];
    let banner = [HTML, el("body", &[], ""), el("div", &["fl-beta"], "")];
    for width in [320, 360, PHONE, 600, 768, 900, 901, 1000, 1024, 1280, 1920] {
        let root = [el("html", &[], "")];
        let header = length(&rules, &value(&rules, &root, "--fl-header-h", width).unwrap(), width, 16.0).unwrap();
        let gap = length(&rules, &value(&rules, &root, "--fl-anchor-gap", width).unwrap(), width, 16.0).unwrap();
        assert_eq!(header, 42.0, "the strip at {width} px");
        // the scroll padding of the page is the strip and the gap
        let padding = length(&rules, &value(&rules, &root, "scroll-padding-top", width).expect("scroll-padding-top on the root"), width, 16.0).unwrap();
        assert_eq!(padding, header + gap, "the scroll padding at {width} px");
        // the strip has that height and no rule gives it another one
        assert_eq!(value(&rules, &navbar, "min-height", width).as_deref(), Some("42px"), "the strip at {width} px");
        for prop in ["height", "max-height", "padding-bottom"] {
            assert_eq!(value(&rules, &navbar, prop, width).as_deref().filter(|v| *v != "0"), None, "the strip has `{prop}` at {width} px");
        }
        // the banner hangs from the lower edge of the strip, and scrolls away with the page: no second bar stays under the strip
        assert_eq!(value(&rules, &banner, "top", width).as_deref(), Some("42px"), "the banner at {width} px");
        assert_eq!(value(&rules, &banner, "position", width).as_deref(), Some("absolute"), "the banner at {width} px");
        assert_eq!(value(&rules, &[HTML, el("body", &[], ""), el("nav", &["navbar"], "")], "position", width).as_deref(), Some("fixed"));
    }
    // the two numbers are written once, with no media query
    let sources: Vec<Rule> = rules_of(FLORA).into_iter().filter(|r| r.body.contains("--fl-header-h:")).collect();
    assert_eq!(sources.len(), 1, "--fl-header-h has one place");
    assert!(sources[0].media.is_empty() && sources[0].selector == ":root");
}

#[test]
fn no_element_states_an_offset_for_the_jump_and_every_sticky_column_hangs_from_the_strip() {
    for (name, css) in ALL_SHEETS {
        let css = strip_comments(css);
        assert!(!css.contains("--fl-nav-h"), "{name} reads a variable that nobody sets");
        for r in rules_of(&css) {
            for decl in r.body.split(';') {
                let Some((k, v)) = decl.split_once(':') else { continue };
                let (k, v) = (k.trim(), v.trim());
                // a margin or a padding of the scroll is the page's, not an element's
                assert!(!k.starts_with("scroll-margin"), "{name}: {} has {k}: {v}", r.selector);
                if k.starts_with("scroll-padding") {
                    assert!(r.selector == "html" && name == "flora.css", "{name}: {} has {k}: {v}", r.selector);
                }
            }
            if r.body.split(';').any(|d| d.split_whitespace().collect::<String>() == "position:sticky") {
                let top = r.body.split(';').filter_map(|d| d.split_once(':')).find(|(k, _)| k.trim() == "top").map(|(_, v)| v.trim().to_string());
                assert!(
                    top.as_deref().is_some_and(|t| t.contains("var(--fl-header-h)") && t.contains("var(--fl-anchor-gap)")),
                    "{name}: the sticky {} has top {top:?}",
                    r.selector
                );
            }
        }
    }
}

#[test]
fn the_scripts_that_scroll_leave_the_offset_to_the_page() {
    // A script scrolls with scrollIntoView, and the browser puts the element at the scroll padding. A script that adds its own offset
    // (scrollTo, scrollBy, a number) would drift from the strip.
    let scripts: [(&str, &str); 13] = [
        ("site-nav.js", include_str!("../../templates/site-nav.js")),
        ("docs-widgets.js", include_str!("../../templates/docs-widgets.js")),
        ("azul-search.js", include_str!("../../templates/azul-search.js")),
        ("docs-justify.js", include_str!("../../templates/docs-justify.js")),
        ("azul-review.js", include_str!("../../templates/azul-review.js")),
        ("example-blocks.js", include_str!("../../templates/example-blocks.js")),
        ("notify.js", include_str!("../../templates/notify.js")),
        ("the anchor script of docgen/mod.rs", include_str!("mod.rs")),
        ("api-nav.js", include_str!("../../templates/api-nav.js")),
        ("api-lang.js", include_str!("../../templates/api-lang.js")),
        ("the scripts of docgen/apidocs.rs", include_str!("apidocs.rs")),
        ("docgen/guide.rs", include_str!("guide.rs")),
        ("docgen/product_docs.rs", include_str!("product_docs.rs")),
    ];
    for (name, js) in scripts {
        for bad in ["window.scrollTo(", "window.scrollBy(", "window.scroll(", "document.documentElement.scrollTop =", "document.body.scrollTop =", "scrollY -", "scrollY +", "pageYOffset"] {
            // the Rust files carry the words in tests too: only the part before the tests counts
            let source = js.split("#[cfg(test)]").next().unwrap();
            assert!(!source.contains(bad), "{name} scrolls by itself with `{bad}`");
        }
    }
    let anchor = include_str!("mod.rs");
    assert!(anchor.contains("h.scrollIntoView({ behavior: 'auto', block: 'start' });"), "the heading of the guide scrolls to the top of the page");
    assert!(
        include_str!("../../templates/api-nav.js").contains("t.el.scrollIntoView({ behavior: 'auto', block: 'start' });"),
        "a deep link of the API scrolls to the top of the page"
    );
    // the page does not scroll smoothly into a place that the strip then covers
    assert!(strip_comments(FLORA).contains("scroll-behavior: auto;"));
}

// ======================================================================================================================
// The masonry: one utility for the widgets and the use cases of the SDK
// ======================================================================================================================

#[test]
fn the_masonry_has_one_column_on_a_phone_two_from_650_and_three_on_a_wide_page_that_asks_for_it() {
    let rules = sheets(&[FLORA]);
    let chain = |classes: &'static [&'static str]| vec![HTML, el("body", &[], ""), MAIN, el("section", &[], ""), el("div", classes, "")];
    let columns = |classes: &'static [&'static str], width: u32| value(&rules, &chain(classes), "column-count", width);
    for width in [320, PHONE, 600, 649] {
        assert_eq!(columns(&["masonry"], width).as_deref(), Some("1"), "{width} px");
        assert_eq!(columns(&["masonry", "masonry-wide"], width).as_deref(), Some("1"), "{width} px");
    }
    for width in [650, 768, 1000, 1279] {
        assert_eq!(columns(&["masonry"], width).as_deref(), Some("2"), "{width} px");
        assert_eq!(columns(&["masonry", "masonry-wide"], width).as_deref(), Some("2"), "{width} px");
    }
    for width in [1280, 1920] {
        assert_eq!(columns(&["masonry"], width).as_deref(), Some("2"), "the SDK keeps two columns at {width} px");
        assert_eq!(columns(&["masonry", "masonry-wide"], width).as_deref(), Some("3"), "the widgets have three at {width} px");
    }
    // a card does not break across columns, and has a gap under it
    let card = {
        let mut c = chain(&["masonry"]);
        c.push(el("article", &[], ""));
        c
    };
    assert_eq!(value(&rules, &card, "break-inside", 1280).as_deref(), Some("avoid"));
    assert!(margin_px(&rules, &card, "bottom", 1280).unwrap() >= 24.0);
}

#[test]
fn no_card_and_no_code_box_has_a_height_or_a_row_of_equal_height() {
    // The classes that make the cards and the boxes of code of the two masonry pages. A rule of one of them may cap a height
    // (max-height, where the code scrolls) and may not fix one.
    const BOXES: [&str; 11] = [
        ".masonry", ".wg-grid", ".wg-card", ".wg-stage", ".wg-code", ".wg-pane", ".sdk-use-case", ".sdk-use-case-grid", ".example-code", ".code-panel", ".feature-code",
    ];
    const FIXED: [&str; 8] = ["height", "min-height", "grid-template-rows", "grid-auto-rows", "grid-row", "aspect-ratio", "flex-basis", "align-content"];
    for (name, css) in ALL_SHEETS {
        for r in rules_of(css) {
            for sel in split_list(&r.selector) {
                let last = sel.split(|c: char| c.is_whitespace() || c == '>').filter(|t| !t.is_empty()).last().unwrap_or("");
                let Some(class) = BOXES.iter().find(|b| last == **b || last.starts_with(&format!("{}.", b)) || last.starts_with(&format!("{}:", b))) else { continue };
                for decl in r.body.split(';') {
                    let Some((k, v)) = decl.split_once(':') else { continue };
                    let k = k.trim();
                    assert!(!FIXED.contains(&k), "{name}: {sel} ({class}) has {k}: {}", v.trim());
                    assert!(!(k == "align-items" && v.trim() == "stretch"), "{name}: {sel} stretches its cards to a row");
                    assert!(!(k == "display" && v.trim() == "grid" && (*class == ".wg-grid" || *class == ".sdk-use-case-grid")), "{name}: {sel} is a CSS grid, not a masonry");
                }
            }
        }
    }
    // the box that showed a short example in half an empty box is gone
    assert!(!strip_comments(LANDING).contains("min-height: 420px"));
}

// ======================================================================================================================
// Code in a running text
// ======================================================================================================================

pub(super) fn be16(b: &[u8], o: usize) -> usize {
    usize::from(u16::from_be_bytes([b[o], b[o + 1]]))
}

pub(super) fn be_i16(b: &[u8], o: usize) -> i32 {
    i32::from(i16::from_be_bytes([b[o], b[o + 1]]))
}

pub(super) fn be32(b: &[u8], o: usize) -> usize {
    u32::from_be_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]) as usize
}

/// The bytes of a table of an sfnt file.
pub(super) fn table<'a>(font: &'a [u8], tag: &str) -> &'a [u8] {
    for i in 0..be16(font, 4) {
        let rec = 12 + 16 * i;
        if &font[rec..rec + 4] == tag.as_bytes() {
            let (off, len) = (be32(font, rec + 8), be32(font, rec + 12));
            return &font[off..off + len];
        }
    }
    panic!("the font has no table {tag}");
}

/// OS/2 sxHeight, in units of the em.
fn x_height(font: &[u8]) -> (f64, f64) {
    let upem = be16(table(font, "head"), 18) as f64;
    (f64::from(be_i16(table(font, "OS/2"), 86)), upem)
}

/// What the table MVAR adds to the x-height at weight `wght` (the one record `xhgt`, one region list on the weight axis).
fn mvar_x_height_delta(font: &[u8], wght: f64) -> f64 {
    let fvar = table(font, "fvar");
    let axes_at = be16(fvar, 4);
    let (axis_count, axis_size) = (be16(fvar, 8), be16(fvar, 10));
    assert_eq!(axis_count, 1, "the code font has one axis, the weight");
    let fixed = |o: usize| f64::from(be32(fvar, o) as u32 as i32) / 65536.0;
    let mut coord = None;
    for a in 0..axis_count {
        let at = axes_at + a * axis_size;
        if &fvar[at..at + 4] == b"wght" {
            let (min, default, max) = (fixed(at + 4), fixed(at + 8), fixed(at + 12));
            coord = Some(if wght >= default { (wght - default) / (max - default) } else { (wght - default) / (default - min) });
        }
    }
    let coord = coord.expect("a weight axis");
    let mvar = table(font, "MVAR");
    let (record_size, record_count, store) = (be16(mvar, 6), be16(mvar, 8), be16(mvar, 10));
    let mut found = None;
    for r in 0..record_count {
        let at = 12 + r * record_size;
        if &mvar[at..at + 4] == b"xhgt" {
            found = Some((be16(mvar, at + 4), be16(mvar, at + 6)));
        }
    }
    let (outer, inner) = found.expect("an xhgt record in MVAR");
    let ivs = &mvar[store..];
    let regions = &ivs[be32(ivs, 2)..];
    let axis_count = be16(regions, 0);
    let data = &ivs[be32(ivs, 8 + 4 * outer)..];
    let (word_count, region_count) = (be16(data, 2) & 0x7fff, be16(data, 4));
    let row_size = word_count * 2 + (region_count - word_count);
    let mut at = 6 + 2 * region_count + inner * row_size;
    let f2dot14 = |o: usize| f64::from(be_i16(regions, o)) / 16384.0;
    let mut delta = 0.0;
    for k in 0..region_count {
        let delta_k = if k < word_count {
            let d = be_i16(data, at);
            at += 2;
            f64::from(d)
        } else {
            let d = data[at] as i8;
            at += 1;
            f64::from(d)
        };
        let region = be16(data, 6 + 2 * k);
        let base = 4 + region * axis_count * 6;
        let (start, peak, end) = (f2dot14(base), f2dot14(base + 2), f2dot14(base + 4));
        let scalar = if coord == peak || peak == 0.0 {
            1.0
        } else if coord <= start || coord >= end {
            0.0
        } else if coord < peak {
            (coord - start) / (peak - start)
        } else {
            (end - coord) / (end - peak)
        };
        delta += delta_k * scalar;
    }
    delta
}

/// The rule of flora.css that styles code in a running text.
fn inline_code_rule() -> Rule {
    rules_of(FLORA).into_iter().find(|r| r.selector.contains(":not(pre) > code")).expect("the rule of code in a running text")
}

fn declared(rule: &Rule, prop: &str) -> Option<String> {
    rule.body.split(';').filter_map(|d| d.split_once(':')).find(|(k, _)| k.trim() == prop).map(|(_, v)| v.trim().to_string())
}

#[test]
fn code_in_a_running_text_is_regular_and_as_tall_in_its_small_letters_as_the_text_around_it() {
    let calmet = include_bytes!("../../fonts/CalmetUI-Regular.ttf");
    let mono = include_bytes!("../../fonts/RedHatMono-VariableFont_wght.ttf");
    let (text_x, text_upem) = x_height(calmet);
    let (mono_x, mono_upem) = x_height(mono);
    assert_eq!((text_x, text_upem, mono_x, mono_upem), (429.0, 1000.0, 488.0, 1000.0), "the fonts of the site changed: measure again");
    assert_eq!(mvar_x_height_delta(mono, 400.0), 0.0, "the regular weight is the default of the axis: no change of the x-height");
    let wanted = (text_x / text_upem) / (mono_x / mono_upem);

    let rules = rules_of(FLORA);
    let root = [el("html", &[], "")];
    let size = value(&rules, &root, "--fl-code-size", 1280).expect("--fl-code-size on the root");
    let em: f64 = size.strip_suffix("em").expect("a size in em").parse().unwrap();
    assert_eq!(em, (wanted * 100.0).round() / 100.0, "the size is the ratio of the x-heights ({wanted}) in two places");
    // the small letters of the code stand as tall as the small letters of the text: within 3 percent
    let code_x = em * mono_x / mono_upem;
    assert!((code_x / (text_x / text_upem) - 1.0).abs() <= 0.03, "the code is {code_x} em high in its small letters, the text {} em", text_x / text_upem);
    assert_eq!(value(&rules, &root, "--fl-code-weight", 1280).as_deref(), Some("400"), "code is never bold");
    assert!((0.82..=0.9).contains(&em), "{em}");

    // the weight is a real face of the variable font of the page, so the browser draws nothing false
    let flora = strip_comments(FLORA);
    let face = rule_of(&flora, "font-family: 'Red Hat Mono'");
    assert!(face.contains("font-weight: 300 700") && face.contains("RedHatMono-VariableFont_wght.ttf"), "{face}");
    assert!(flora.contains("font-synthesis-weight: none"), "the browser never draws a false bold");
}

#[test]
fn code_in_a_running_text_has_one_rule_with_the_two_tokens_and_a_padding_that_scales() {
    let rule = inline_code_rule();
    assert!(rule.selector.contains(":not(pre) > kbd"), "the keys have the look of the code");
    assert_eq!(declared(&rule, "font-size").as_deref(), Some("var(--fl-code-size)"));
    assert_eq!(declared(&rule, "font-weight").as_deref(), Some("var(--fl-code-weight) !important"), "the weight beats `font-weight: 400 !important` of the sheet");
    assert_eq!(declared(&rule, "line-height").as_deref(), Some("1"), "a line that holds code is no taller than another");
    let padding = declared(&rule, "padding").unwrap();
    assert!(padding.split_whitespace().all(|p| p.ends_with("em")), "the padding is in em of the code itself: {padding}");
    assert!(declared(&rule, "background").is_some() && declared(&rule, "border").is_some(), "the chip stays");
    // a heading that holds code gives the code its size, and the weight of code
    let heading = rules_of(FLORA).into_iter().find(|r| r.selector.contains("h2 code")).expect("the rule of code in a heading");
    for tag in ["h1 code", "h2 code", "h3 code", "h4 code"] {
        assert!(heading.selector.contains(tag), "{tag}");
    }
    assert_eq!(declared(&heading, "font-size").as_deref(), Some("inherit"));
    assert_eq!(declared(&heading, "font-weight").as_deref(), Some("var(--fl-code-weight) !important"), "a heading is no reason to bold the code in it");
}

#[test]
fn no_other_rule_sizes_code_in_a_running_text() {
    for (name, css) in ALL_SHEETS {
        for r in rules_of(css) {
            for sel in split_list(&r.selector) {
                let last = sel.split(|c: char| c.is_whitespace() || c == '>').filter(|t| !t.is_empty()).last().unwrap_or("");
                let inline = last == "code" || last == "kbd" || last.starts_with("code[") || last.starts_with("code.");
                let block = sel.contains("pre") || sel.contains("example-code") || sel.contains("language-") || sel.contains(".command") || sel.contains("install-");
                if !inline || block {
                    continue;
                }
                for decl in r.body.split(';') {
                    if let Some((k, v)) = decl.split_once(':') {
                        let (k, v) = (k.trim(), v.trim());
                        if k == "font-size" {
                            assert!(
                                matches!(v, "inherit" | "var(--fl-code-size)"),
                                "{name}: {sel} sizes code with {v}: the size of code in a text is --fl-code-size"
                            );
                        }
                        if k == "font-weight" {
                            assert!(v.starts_with("var(--fl-code-weight)"), "{name}: {sel} sets the weight {v}");
                        }
                    }
                }
            }
        }
    }
}

// ======================================================================================================================
// Inline code is never bold
// ======================================================================================================================

/// The tag a selector styles: the last compound without its classes, ids and pseudo-classes. `th code` gives `code`.
fn subject_tag(selector: &str) -> &str {
    let last = selector.split(|c: char| c.is_whitespace() || matches!(c, '>' | '+' | '~')).filter(|t| !t.is_empty()).last().unwrap_or("");
    last.split(|c: char| matches!(c, '.' | '#' | '[' | ':')).next().unwrap_or("")
}

/// The numeric weight of a value of `font-weight`, with `var(--fl-code-weight)` read from the root. `None` for a value that
/// does not say a weight (`inherit` takes the weight of the bold text around the code).
fn weight_number(rules: &[Rule], v: &str) -> Option<u32> {
    let v = v.replace("!important", "");
    let v = v.trim();
    match v {
        "normal" | "lighter" => Some(400),
        "bold" | "bolder" => Some(700),
        _ => match v.strip_prefix("var(").and_then(|r| r.strip_suffix(')')) {
            Some(name) => value(rules, &[el("html", &[], "")], name.trim(), 1280).and_then(|t| t.parse().ok()),
            None => v.parse().ok(),
        },
    }
}

#[test]
fn no_rule_gives_code_a_weight_above_normal() {
    let mut seen = 0;
    for (name, css) in ALL_SHEETS {
        let rules = rules_of(css);
        for r in &rules {
            for decl in r.body.split(';') {
                let Some((k, v)) = decl.split_once(':') else { continue };
                if k.trim() == "--fl-code-weight" {
                    assert!(weight_number(&rules, v).is_some_and(|w| w <= 400), "{name}: the token of the weight of code is {v}");
                    seen += 1;
                }
            }
            let mut about_code = false;
            for sel in split_list(&r.selector) {
                if !matches!(subject_tag(sel), "code" | "kbd" | "samp") {
                    continue;
                }
                for decl in r.body.split(';') {
                    let Some((k, v)) = decl.split_once(':') else { continue };
                    if k.trim() == "font-weight" {
                        let weight = weight_number(&rules, v);
                        assert!(weight.is_some_and(|w| w <= 400), "{name}: `{sel}` gives code the weight {}: code is never bold", v.trim());
                        about_code = true;
                    }
                }
            }
            seen += usize::from(about_code);
        }
    }
    // the token, the rule of the inline code and the rule of the code in a heading
    assert_eq!(seen, 3, "the rules about the weight of code changed: read this test again");
}

#[test]
fn only_the_sheet_rule_and_the_two_rules_of_code_force_a_weight() {
    // A bold element around code (a strong, a b, a table head, a term, a heading) cannot reach the code: the code declares its own
    // weight with !important, and the only other forced weight is the 400 of every element.
    let mut forced: Vec<(String, String, String)> = Vec::new();
    for (name, css) in ALL_SHEETS {
        for r in rules_of(css) {
            for decl in r.body.split(';') {
                if let Some((k, v)) = decl.split_once(':') {
                    if k.trim() == "font-weight" && v.contains("!important") {
                        forced.push((name.to_string(), r.selector.split_whitespace().collect::<Vec<_>>().join(" "), v.trim().to_string()));
                    }
                }
            }
        }
    }
    let rules = rules_of(FLORA);
    assert_eq!(forced.len(), 3, "{forced:?}");
    assert_eq!(forced[0], ("flora.css".into(), ":not(pre) > code, :not(pre) > kbd".into(), "var(--fl-code-weight) !important".into()));
    assert!(forced[1].1.starts_with("h1 code, h2 code") && forced[1].2 == "var(--fl-code-weight) !important", "{:?}", forced[1]);
    assert_eq!((forced[2].0.as_str(), forced[2].1.as_str(), forced[2].2.as_str()), ("flora.css", "*", "400 !important"));
    for (_, _, v) in forced.iter().take(2) {
        assert_eq!(weight_number(&rules, v), Some(400));
    }
}

#[test]
fn bold_markdown_around_code_renders_plain_code_that_the_rule_of_code_reaches() {
    let html = super::blog::render_markdown(
        "**`_delete`** and __`last_sync: i64?`__ and ***`x`***\n\n| `Call` | Returns |\n|---|---|\n| **`a`** | `b` |\n\n## The `Dom` type\n\nTerm\n: **`c`**\n",
    );
    for expected in [
        "<strong><code>_delete</code></strong>",
        // two underscores are an underline in this renderer, not bold
        "<u><code>last_sync: i64?</code></u>",
        "<em><strong><code>x</code></strong></em>",
        "<th><code>Call</code></th>",
        "<td><strong><code>a</code></strong></td>",
        "<td><code>b</code></td>",
        "<code>Dom</code>",
    ] {
        assert!(html.contains(expected), "{expected} is not in {html}");
    }
    // the renderer writes no weight of its own: no style, no class, no <b> around the code
    assert!(!html.contains("style=") && !html.contains("<b>") && !html.contains("font-weight"), "{html}");
    assert!(html.matches("<code").count() >= 7 && html.matches("<code>").count() == html.matches("<code").count(), "{html}");
    // the one rule of code reaches the code in every parent but a <pre>, and gives it the weight of code
    let rule = inline_code_rule();
    assert!(rule.selector.contains(":not(pre) > code"), "{}", rule.selector);
    let rules = rules_of(FLORA);
    let weight = declared(&rule, "font-weight").unwrap();
    assert_eq!(weight_number(&rules, &weight), Some(400));
}

#[test]
fn no_generator_wraps_code_in_bold() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join("docgen");
    let bold_code = regex::Regex::new(r"(?s)<(strong|b)(\s[^>]*)?>\s*<code").unwrap();
    let mut files = 0;
    for entry in walkdir::WalkDir::new(&root).into_iter().filter_map(Result::ok) {
        let path = entry.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if !name.ends_with(".rs") || name.ends_with("_test.rs") {
            continue;
        }
        let text = std::fs::read_to_string(path).unwrap();
        files += 1;
        assert!(!bold_code.is_match(&text), "{}: a generator writes <strong><code>: code is never bold, write the plain code", path.display());
    }
    assert!(files > 20, "only {files} generators read");
}

#[test]
fn rule_of_cuts_from_the_selector_to_the_first_closing_brace() {
    let css = ".a { color: red; }\n.b { color: blue; margin: 0; }\n";
    assert_eq!(rule_of(css, ".b {"), ".b { color: blue; margin: 0; ");
    assert_eq!(rule_of(css, ".a"), ".a { color: red; ");
}

#[test]
fn css_rule_cuts_the_rule_that_starts_a_line_and_the_rule_of_a_media_block_at_its_own_brace() {
    let css = ".a b { x: 1; }\n.b {\n    x: 2;\n}\n@media (max-width: 1px) {\n    .b {\n        y: 3;\n    }\n}\n";
    assert_eq!(css_rule(css, ".b"), ".b {\n    x: 2;");
    assert_eq!(css_rule(css, "    .b"), "    .b {\n        y: 3;");
}
