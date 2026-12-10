//! Every CSS string a widget of the sidebar family and the sheets writes parses WITHOUT a dropped declaration.
//!
//! `Dom::with_css` parses its text and forgets what the parser could not read: a declaration with a value the parser does not know
//! is DROPPED without a word, and the element is simply drawn without it. `background: currentColor` was written for the grips of
//! the sidebar's handle, the action sheet and the preview's bottom pane (and the bottom sheet): the parser had no `currentColor` for
//! a background, so the pills were never painted, in any surface, and no test noticed because the node existed. (The parser takes
//! `currentColor` for a background now; the positive control below uses a value it still drops.)
//!
//! This test reads the SOURCES of the widgets, takes every string literal that is a list of CSS declarations (its first name is a
//! property the parser knows) and parses it the way `Dom::with_css` does (`* { text }`), asking for the parser's warnings. A
//! `format!` template is linted without the declarations that hold a placeholder (their values are the widget's to compute; the
//! constant parts are the ones that can be written wrong for good). What it cannot see: a value assembled from several literals, a
//! property that does what the parser knows but not what the author meant. The list of sources is the family's, the bottom sheet's
//! and the tab widgets'; extend it with a widget, and every dropped declaration it reports is either fixed or named below with its
//! reason.

use azul_css::{
    parser2::{new_from_str, CssParseWarnMsgInner},
    props::property::{get_css_key_map, CssKeyMap, CssPropertyType},
};

/// The widgets whose CSS strings are linted: `(file, source)`.
const SOURCES: [(&str, &str); 9] = [
    ("sidebar.rs", include_str!("../src/widgets/sidebar.rs")),
    ("preview.rs", include_str!("../src/widgets/preview.rs")),
    ("action_sheet.rs", include_str!("../src/widgets/action_sheet.rs")),
    ("location_bar.rs", include_str!("../src/widgets/location_bar.rs")),
    ("app_frame.rs", include_str!("../src/widgets/app_frame.rs")),
    ("bottom_sheet.rs", include_str!("../src/widgets/bottom_sheet.rs")),
    ("tab_strip.rs", include_str!("../src/widgets/tab_strip.rs")),
    ("tab_row.rs", include_str!("../src/widgets/tab_row.rs")),
    ("tab_content_toggle.rs", include_str!("../src/widgets/tab_content_toggle.rs")),
];

/// Declarations the parser reports and that are meant: `(file, the declaration's text, why)`. Each entry is one literal the test
/// would otherwise name; there are none yet.
const ALLOWED: [(&str, &str, &str); 0] = [];

/// Every `"..."` literal in `src` with its escapes decoded (a `\` at the end of a line joins the next one). Comments and char
/// literals that hold a quote are skipped; raw strings are not used by the widgets.
fn string_literals(src: &str) -> Vec<String> {
    let b: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == '/' && b.get(i + 1) == Some(&'/') {
            while i < b.len() && b[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if b[i] == '/' && b.get(i + 1) == Some(&'*') {
            i += 2;
            while i + 1 < b.len() && !(b[i] == '*' && b[i + 1] == '/') {
                i += 1;
            }
            i += 2;
            continue;
        }
        if b[i] == '\'' && b.get(i + 1) == Some(&'"') && b.get(i + 2) == Some(&'\'') {
            i += 3;
            continue;
        }
        if b[i] != '"' {
            i += 1;
            continue;
        }
        i += 1;
        let mut s = String::new();
        while i < b.len() && b[i] != '"' {
            if b[i] == '\\' {
                match b.get(i + 1) {
                    Some('\n') => {
                        i += 2;
                        while i < b.len() && b[i].is_whitespace() {
                            i += 1;
                        }
                        continue;
                    }
                    Some('n') => s.push('\n'),
                    Some('t') => s.push('\t'),
                    Some(c) => s.push(*c),
                    None => {}
                }
                i += 2;
                continue;
            }
            s.push(b[i]);
            i += 1;
        }
        i += 1;
        out.push(s);
    }
    out
}

/// The sentinel that stands for a `format!` placeholder once the escaped braces are decoded.
const PLACEHOLDER: char = '\u{1}';

/// Whether `chars` hold a `format!` placeholder at `i`: `{`, the name and format spec of an argument, `}` (a block of CSS opens with
/// `{` and a blank).
fn placeholder_at(chars: &[char], i: usize) -> Option<usize> {
    let mut j = i + 1;
    while j < chars.len() && (chars[j].is_ascii_alphanumeric() || "_.:?#<>^+-".contains(chars[j])) {
        j += 1;
    }
    (chars.get(j) == Some(&'}')).then_some(j + 1)
}

/// `text` of a `format!` template with `{{` and `}}` decoded and every `{...}` placeholder replaced by [`PLACEHOLDER`]; the braces of
/// a plain literal (`@theme(flora) { .. }`) stay.
fn decode_template(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        match (chars[i], chars.get(i + 1)) {
            ('{', Some('{')) => {
                out.push('{');
                i += 2;
            }
            ('}', Some('}')) => {
                out.push('}');
                i += 2;
            }
            ('{', _) => {
                if let Some(end) = placeholder_at(&chars, i) {
                    out.push(PLACEHOLDER);
                    i = end;
                } else {
                    out.push('{');
                    i += 1;
                }
            }
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// The top-level parts of a declaration list: each declaration (up to its `;`) and each block (a nested rule or an `@` rule, up to its
/// closing brace).
fn parts_of(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    for c in text.chars() {
        current.push(c);
        match c {
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    parts.push(core::mem::take(&mut current));
                }
            }
            ';' if depth == 0 => parts.push(core::mem::take(&mut current)),
            _ => {}
        }
    }
    if !current.trim().is_empty() {
        parts.push(current);
    }
    parts
}

/// The parts of the literal that can be linted: none of a template's parts that hold a placeholder.
fn lintable(text: &str) -> String {
    let decoded = decode_template(text);
    parts_of(&decoded).into_iter().filter(|part| !part.contains(PLACEHOLDER)).collect::<Vec<_>>().join("")
}

/// Whether `text` is a list of CSS declarations: its first name is a property the parser knows (or a custom one).
fn is_a_declaration_list(text: &str, map: &CssKeyMap) -> bool {
    let first = text.trim_start();
    let Some((name, rest)) = first.split_once(':') else {
        return false;
    };
    let name = name.trim();
    let name_is_a_name = !name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    name_is_a_name && !rest.trim().is_empty() && (name.starts_with("--") || CssPropertyType::from_str(name, map).is_some())
}

/// The parser's warnings for `text` as `Dom::with_css` reads it.
fn warnings_of(text: &str) -> Vec<String> {
    let wrapped = format!("* {{\n{text}\n}}");
    let (_, warnings) = new_from_str(&wrapped);
    warnings
        .iter()
        .map(|w| match &w.warning {
            CssParseWarnMsgInner::SkippedDeclaration { key, .. } => format!("a declaration of `{key}` was dropped: {:?}", w.warning),
            other => format!("{other:?}"),
        })
        .collect()
}

#[test]
fn the_lint_sees_a_dropped_declaration_and_a_kept_one() {
    // the positive control: without it a lint that reads nothing would pass for ever
    assert!(!warnings_of("width: 4px; height: tall; opacity: 0.5;").is_empty(), "`height: tall` is dropped by the parser");
    assert!(warnings_of("width: 4px; background: system:text; opacity: 0.5;").is_empty(), "`background: system:text` parses");
    let map = get_css_key_map();
    assert!(is_a_declaration_list("width: 4px; height: 2px;", &map));
    assert!(!is_a_declaration_list("LocationBar: the folders past the limit were dropped", &map));
    assert!(!is_a_declaration_list("Last report: nothing", &map));
    // a template is linted without the parts that hold a placeholder
    assert_eq!(lintable("width: {w}px; height: 4px;"), " height: 4px;");
    assert_eq!(lintable("a: 1px; :hover {{ background: {}; }} b: 2px;"), "a: 1px; b: 2px;");
    // the braces of a plain literal are blocks, not placeholders
    assert_eq!(
        lintable("a: 1px; @theme(flora) { font-size: 11px; } b: 2px;"),
        "a: 1px; @theme(flora) { font-size: 11px; } b: 2px;"
    );
}

#[test]
fn every_css_string_of_the_widget_family_keeps_all_its_declarations() {
    let map = get_css_key_map();
    let mut findings = Vec::new();
    let mut linted = 0usize;
    for (file, source) in SOURCES {
        for literal in string_literals(source) {
            if !is_a_declaration_list(&literal, &map) && !is_a_declaration_list(&decode_template(&literal).replace(PLACEHOLDER, "0"), &map) {
                continue;
            }
            let text = lintable(&literal);
            if text.trim().is_empty() {
                continue;
            }
            linted += 1;
            for warning in warnings_of(&text) {
                if ALLOWED.iter().any(|(f, declaration, _)| *f == file && text.contains(declaration)) {
                    continue;
                }
                findings.push(format!("{file}: \"{}\": {warning}", literal.replace('\n', " ")));
            }
        }
    }
    assert!(linted > 100, "premise: the lint reads the widgets' CSS (it linted {linted} strings)");
    assert!(findings.is_empty(), "a declaration of a widget's CSS is dropped by the parser:\n{}", findings.join("\n"));
}
