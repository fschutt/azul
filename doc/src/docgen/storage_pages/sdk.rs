//! The use case blocks of the Storage SDK page.
//!
//! Every use case becomes one feature block of the product page: its title, its sentence, the
//! example for the language the reader picked, and the label "Status: planned". The examples of all
//! languages sit in one JSON block of the page, and `storage-pages.js` swaps the text of each code
//! block when the picker changes. The block shows the Rust example until the script runs.
//!
//! This module uses only `std`, so that it can be tried on its own.

use crate::docgen::storage_sdk::Snippets;

/// The language the page shows before the picker has spoken. It is the default of the picker.
pub const DEFAULT_LANG: &str = "rust";

/// One use case as the page shows it.
#[derive(Debug, Clone)]
pub struct Block {
    pub name: String,
    pub text: String,
    /// The code block with its Copy button, as HTML.
    pub code: String,
}

/// Text for an HTML body or an attribute.
pub fn esc_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// A JSON string that is also safe inside a `<script>` element.
pub fn json_str(s: &str) -> String {
    let mut out = String::from('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '<' => out.push_str("\\u003c"),
            '>' => out.push_str("\\u003e"),
            '&' => out.push_str("\\u0026"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The JSON the script reads: the ids of the use cases and, per language, one example for each.
pub fn snippets_json(snips: &Snippets) -> String {
    let ids: Vec<String> = snips.cases.iter().map(|c| json_str(&c.id)).collect();
    let langs: Vec<String> = snips
        .rows
        .iter()
        .map(|(id, _ext, programs)| {
            let items: Vec<String> = programs.iter().map(|p| json_str(p)).collect();
            format!("{}:[{}]", json_str(id), items.join(","))
        })
        .collect();
    format!(
        "{{\"fallback\":{},\"ids\":[{}],\"langs\":{{{}}}}}",
        json_str(DEFAULT_LANG),
        ids.join(","),
        langs.join(",")
    )
}

/// The code block of one use case.
fn code_block(id: &str, title: &str, code: &str) -> String {
    let id = esc_html(id);
    format!(
        "<div class=\"sp-code\">\n\
         <div class=\"sp-code-bar\"><button type=\"button\" class=\"copy-btn sp-copy\" \
         data-target=\"sp-code-{id}\" aria-label=\"Copy the example: {title}\">Copy</button></div>\n\
         <pre class=\"sp-pre\" tabindex=\"0\" role=\"group\" aria-label=\"{title}\">\
         <code id=\"sp-code-{id}\">{code}</code></pre>\n\
         </div>",
        title = esc_html(title),
        code = esc_html(code),
    )
}

/// The use cases of the page, in order.
pub fn blocks(snips: &Snippets) -> Vec<Block> {
    let default_row = snips
        .rows
        .iter()
        .find(|(id, _, _)| *id == DEFAULT_LANG)
        .map(|(_, _, p)| p.as_slice())
        .unwrap_or(&[]);
    snips
        .cases
        .iter()
        .enumerate()
        .map(|(i, case)| Block {
            name: case.title.clone(),
            text: case.text.clone(),
            code: code_block(&case.id, &case.title, default_row.get(i).map(String::as_str).unwrap_or("")),
        })
        .collect()
}

/// What goes above the list of use cases: the stylesheet of the page and the language picker.
pub fn head(langbar: &str) -> String {
    format!(
        "<link rel=\"stylesheet\" href=\"/storage-pages.css\">\n\
         <div class=\"sp-langbar\" role=\"group\" aria-label=\"Programming language\">{langbar}</div>\n"
    )
}

/// What goes below the list: the live region of the Copy buttons and the examples of all languages.
pub fn tail(snips: &Snippets) -> String {
    format!(
        "<span id=\"sp-copy-status\" class=\"sp-sr\" role=\"status\" aria-live=\"polite\"></span>\n\
         <script type=\"application/json\" id=\"sp-snippets\">{}</script>\n",
        snippets_json(snips)
    )
}
