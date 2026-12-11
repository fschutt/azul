//! One heading scale: the h1, h2 and h3 of /ui take their size from the same rules as the product pages and the front page.
//!
//! The stylesheets the pages load (flora.css, and ui-landing.css on /ui and on the product pages with a picture or code) are
//! read as the browser reads them: the rules in order, the media queries that apply at a width, the most specific selector
//! wins, a later rule wins over an earlier one, and `var(--x)` is the value of `--x` on `:root` at that width.

const FLORA: &str = include_str!("../../templates/flora.css");
const LANDING: &str = include_str!("../../templates/ui-landing.css");

/// The width of the phone preset of the site.
const PHONE: u32 = 412;
/// The widths a page is looked at: a small phone, the phone preset, a big phone, a tablet, the edge of the tablet, a laptop.
const WIDTHS: [u32; 6] = [360, PHONE, 600, 768, 769, 1280];

struct Rule {
    media: Vec<String>,
    selector: String,
    body: String,
}

/// An element of the page, from the root down: its tag, its classes and its id.
#[derive(Clone)]
struct El {
    tag: &'static str,
    classes: &'static [&'static str],
    id: &'static str,
}

const fn el(tag: &'static str, classes: &'static [&'static str], id: &'static str) -> El {
    El { tag, classes, id }
}

fn strip_comments(css: &str) -> String {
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
fn rules_of(css: &str) -> Vec<Rule> {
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
fn applies(media: &[String], width: u32) -> bool {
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
        } else if ch.is_alphanumeric() || ch == '-' || ch == '_' {
            cur.push(ch);
        } else {
            return None;
        }
    }
    Some((tag, classes, ids))
}

fn specificity(selector: &str) -> (usize, usize, usize) {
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
fn matches(selector: &str, chain: &[El]) -> bool {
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

fn split_list(selector: &str) -> Vec<&str> {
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
fn value(rules: &[Rule], chain: &[El], prop: &str, width: u32) -> Option<String> {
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
