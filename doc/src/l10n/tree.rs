//! The finished pages: which text of a page is not a key, and the script and the switcher a page that is offered gets.
//!
//! A page is offered in a language only when all its words are keys. [`unmarked`] lists what is left over: a text, or an
//! `alt`, `title`, `aria-label` or `placeholder`, that no marker covers. It leaves out what stays English by rule:
//!
//! - an element that carries `data-i18n-en` (a long text that is not translated yet, a locked document) and what is in it;
//! - code, a command, a script and a style, a `noscript`;
//! - a text that has no word of a language: names, numbers, acronyms and signs.
//!
//! The pass writes the script into a page that is offered, and nothing into any other page.

use std::collections::BTreeSet;

use super::{
    langs::Language,
    scan::{attr, scan, Attr, Ev},
};

/// The address of a page of the site from its path under the site folder (`storage/index.html` is `/storage`).
pub fn page_address(rel: &str) -> String {
    let rel = rel.replace('\\', "/");
    let trimmed = rel.strip_suffix(".html").unwrap_or(&rel);
    let trimmed = trimmed.strip_suffix("index").unwrap_or(trimmed);
    let trimmed = trimmed.trim_end_matches('/');
    format!("/{}", trimmed.trim_start_matches('/'))
}

/// The elements whose text is code or is not read as the text of the page.
pub(super) static CODE_LIKE: [&str; 7] = ["script", "style", "code", "pre", "kbd", "samp", "noscript"];

/// The attributes a reader or a screen reader takes as words.
pub(super) static WORD_ATTRS: [&str; 4] = ["alt", "title", "aria-label", "placeholder"];

/// The words of a text, without the references (`&amp;`).
pub(super) fn words_of(text: &str) -> Vec<String> {
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '&' {
            // a reference runs to the `;` within a few characters
            let rest: String = chars.clone().take(10).collect();
            if let Some(end) = rest.find(';') {
                if rest[..end].chars().all(|c| c.is_ascii_alphanumeric() || c == '#') {
                    for _ in 0..=rest[..end].chars().count() {
                        chars.next();
                    }
                    plain.push(' ');
                    continue;
                }
            }
        }
        plain.push(c);
    }
    plain
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// Whether a word is a name, an acronym or a number: a word no language changes.
fn is_name_like(word: &str) -> bool {
    let letters: Vec<char> = word.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.len() < 2 || word.chars().any(|c| c.is_ascii_digit()) {
        return true;
    }
    if letters.iter().all(|c| c.is_uppercase()) {
        return true;
    }
    // `iOS`, `macOS`, `AzDrive`, `GitHub`: a capital after the first letter
    letters.iter().skip(1).any(|c| c.is_uppercase())
}

/// Whether a text holds a word of a language.
pub fn has_words(text: &str, brands: &BTreeSet<String>) -> bool {
    words_of(text)
        .iter()
        .any(|w| !brands.contains(w.as_str()) && !is_name_like(w))
}

/// Whether an element holds code that a page shows: a command of a terminal panel (`<span class="command">`) or a name of the
/// API reference (`data-raw`, `data-k`, `data-self`), or anything a generator marks with `data-i18n-code`. What a person types and
/// what a program calls is no text of the page.
pub(super) fn is_command(attrs: &[Attr]) -> bool {
    // a paragraph with a drop cap that no generator keyed: its first letter is an element of its own, and the text cannot be cut there
    attr(attrs, "class").is_some_and(|c| c.split_whitespace().any(|t| t == "command" || t == "has-dropcap"))
        || attrs.iter().any(|a| matches!(a.name.as_str(), "data-raw" | "data-k" | "data-self" | "data-i18n-code"))
}

struct Frame {
    /// The element and what is in it stays English.
    island: bool,
    /// A marker covers the whole element: its text and the elements inside.
    covers_all: bool,
    /// The first text of the element is covered (`data-i18n-t`).
    covers_first: bool,
    first_seen: bool,
    name: String,
}

fn shorten(text: &str, short: bool) -> String {
    let one_line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if short {
        one_line.chars().take(70).collect()
    } else {
        one_line
    }
}

/// The texts of a finished page that no marker covers, each cut to a line. `brands` are the names of the files of the
/// catalog.
pub fn unmarked(html: &str, brands: &BTreeSet<String>) -> Vec<String> {
    collect(html, brands, true)
}

/// [`unmarked`] with the whole of each text, for a count of words.
pub fn unmarked_full(html: &str, brands: &BTreeSet<String>) -> Vec<String> {
    collect(html, brands, false)
}

fn collect(html: &str, brands: &BTreeSet<String>, short: bool) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack: Vec<Frame> = Vec::new();
    for event in scan(html) {
        match event {
            Ev::Open { name, attrs, void, .. } => {
                let parent_island = stack.last().is_some_and(|f| f.island);
                let parent_covers = stack.last().is_some_and(|f| f.covers_all);
                let lang = attr(&attrs, "lang");
                let own_island = attrs.iter().any(|a| a.name == "data-i18n-en")
                    || attr(&attrs, "translate") == Some("no")
                    || lang.is_some_and(|l| !l.to_ascii_lowercase().starts_with("en"))
                    || CODE_LIKE.contains(&name.as_str())
                    || is_command(&attrs);
                let island = parent_island || own_island;
                let covers_all = parent_covers
                    || attrs
                        .iter()
                        .any(|a| a.name == "data-i18n" || a.name == "data-i18n-dc");
                if !island && !parent_covers {
                    let marked: Vec<&str> = attr(&attrs, "data-i18n-attr")
                        .map(|list| list.split(',').filter_map(|p| p.split(':').next()).collect())
                        .unwrap_or_default();
                    for word_attr in WORD_ATTRS {
                        if let Some(value) = attr(&attrs, word_attr) {
                            if !marked.contains(&word_attr) && has_words(value, brands) {
                                out.push(if short {
                                    format!("<{name} {word_attr}=\"{}\">", shorten(value, true))
                                } else {
                                    shorten(value, false)
                                });
                            }
                        }
                    }
                    if name == "meta" && attr(&attrs, "name") == Some("description") {
                        if let Some(value) = attr(&attrs, "content") {
                            if !marked.contains(&"content") && has_words(value, brands) {
                                out.push(if short {
                                    format!("<meta description=\"{}\">", shorten(value, true))
                                } else {
                                    shorten(value, false)
                                });
                            }
                        }
                    }
                }
                if !void {
                    stack.push(Frame {
                        island,
                        covers_all,
                        covers_first: attrs.iter().any(|a| a.name == "data-i18n-t"),
                        first_seen: false,
                        name,
                    });
                }
            }
            Ev::Close { name, .. } => {
                if let Some(at) = stack.iter().rposition(|f| f.name == name) {
                    stack.truncate(at);
                }
            }
            Ev::Text { start, end } => {
                let Some(top) = stack.last_mut() else { continue };
                let text = &html[start..end];
                if top.island || top.covers_all || text.trim().is_empty() {
                    continue;
                }
                if top.covers_first && !top.first_seen {
                    top.first_seen = true;
                    continue;
                }
                if has_words(text, brands) {
                    out.push(shorten(text, short));
                }
            }
            Ev::Raw { .. } | Ev::Skip { .. } => {}
        }
    }
    out
}

/// The snippet that goes before `</head>` of a page that is offered. It hides the page while a dictionary is on its way
/// (the page of a visitor of English is never hidden), and loads the script.
///
/// `codes` are the codes of the released languages. The snippet decides as `pick` of `i18n.js` does: the address
/// (`?lang=`), the choice of the visitor, then the first language of the browser that is English or released.
pub fn head_snippet(codes: &[&str]) -> String {
    let list: Vec<String> = codes.iter().map(|c| format!("\"{c}\"")).collect();
    format!(
        "<!--i18n--><script>{boot}</script><style>html[data-i18n-wait] body{{visibility:hidden}}</style>\
         <script src=\"/i18n.js\" defer></script><!--/i18n-->",
        boot = BOOT.replace("__CODES__", &format!("[{}]", list.join(",")))
    )
}

/// The boot script. `__CODES__` is the list of the released codes.
pub static BOOT: &str = "(function(){try{var d=document.documentElement,C=__CODES__,i,n=navigator.languages||[],\
l=new URLSearchParams(location.search).get('lang')||localStorage.getItem('azlin-site-lang');\
function f(x){x=String(x).toLowerCase().split('-')[0];for(var k=0;k<C.length;k++)if(C[k].toLowerCase().split('-')[0]==x)return C[k]}\
if(!l)for(i=0;i<n.length;i++){if(String(n[i]).toLowerCase().split('-')[0]=='en')break;if(f(n[i])){l=n[i];break}}\
if(l&&f(l)&&String(l).toLowerCase().split('-')[0]!='en'){d.setAttribute('data-i18n-wait','');\
setTimeout(function(){d.removeAttribute('data-i18n-wait')},1500)}}catch(e){}})()";

/// The switcher: one line in the footer with the codes of English and of the released languages, in alphabetical order,
/// joined by " / ". The language of the page is in square brackets. Each code is a link that switches the language; its
/// `title` is the name of the language in the language. The script shows the line (it is `hidden` until then) and moves
/// the brackets.
pub fn switcher_html(languages: &[&Language], english: &Language) -> String {
    let mut all: Vec<&Language> = std::iter::once(english).chain(languages.iter().copied()).collect();
    all.sort_by_key(|l| l.code.to_lowercase());
    let links: Vec<String> = all
        .iter()
        .map(|language| {
            let current = language.code == english.code;
            format!(
                "<a href=\"?lang={code}\" lang=\"{code}\" hreflang=\"{code}\" translate=\"no\" data-site-lang=\"{code}\" title=\"{native}\"{aria}>{text}</a>",
                code = language.code,
                native = language.native,
                aria = if current { " aria-current=\"true\"" } else { "" },
                text = if current { format!("[{}]", language.code) } else { language.code.clone() },
            )
        })
        .collect();
    format!(
        "<!--i18n--><p class=\"site-lang\" role=\"group\" aria-label=\"Language\" data-i18n-attr=\"aria-label:shell-language\" hidden>{}</p><!--/i18n-->",
        links.join(" / ")
    )
}

/// The page with its areas, the script and the switcher. `areas` are the dictionaries it needs, in order.
///
/// # Errors
///
/// The page has no `<html>`, no `</head>` or no `</footer>`.
pub fn add_runtime(
    html: &str,
    areas: &[String],
    languages: &[&Language],
    english: &Language,
) -> Result<String, String> {
    let mut html_ins = None;
    let mut head_close = None;
    let mut footer_close = None;
    let mut footer_open = 0;
    let mut last_paragraph = None;
    let mut already = false;
    for event in scan(html) {
        match event {
            Ev::Open { name, ins, attrs, .. } if name == "html" && html_ins.is_none() => {
                already = attr(&attrs, "data-i18n-areas").is_some();
                html_ins = Some(ins);
            }
            Ev::Close { name, start, .. } if name == "head" && head_close.is_none() => head_close = Some(start),
            Ev::Close { name, start, .. } if name == "footer" => footer_close = Some(start),
            Ev::Open { name, end, .. } if name == "footer" => {
                footer_open = end;
                last_paragraph = None;
            }
            Ev::Close { name, end, .. } if name == "p" && end > footer_open => last_paragraph = Some(end),
            _ => {}
        }
    }
    if already {
        return Ok(html.to_string());
    }
    let (Some(html_ins), Some(head_close), Some(footer_close)) = (html_ins, head_close, footer_close) else {
        return Err("a page that is offered needs <html>, </head> and </footer>".to_string());
    };
    let codes: Vec<&str> = languages.iter().map(|l| l.code.as_str()).collect();
    // the line follows the last paragraph of the footer (the credit with A.M.D.G.), else it ends the footer
    let line_at = last_paragraph.filter(|end| *end <= footer_close).unwrap_or(footer_close);
    let mut edits = vec![
        (html_ins, html_ins, format!(" data-i18n-areas=\"{}\"", areas.join(","))),
        (head_close, head_close, head_snippet(&codes)),
        (line_at, line_at, switcher_html(languages, english)),
    ];
    edits.sort_by_key(|(s, _, _)| *s);
    let mut problems = Vec::new();
    let out = super::resolve::apply(html, edits, &mut problems);
    if problems.is_empty() {
        Ok(out)
    } else {
        Err(problems.join("; "))
    }
}

#[cfg(test)]
#[path = "tree_test.rs"]
mod tree_test;
