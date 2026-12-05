//! The use case sections of the Storage SDK page.
//!
//! Every use case is a block with its title, its sentence, the label "Status: planned" and the
//! example for the language the reader picked. The examples of all languages sit in one JSON
//! block of the page, and `storage-pages.js` swaps the text of each code block when the picker
//! changes. The block shows the Rust example until the script runs.

use crate::docgen::storage_sdk::Snippets;

/// The language the page shows before the picker has spoken. It is the default of the picker.
pub const DEFAULT_LANG: &str = "rust";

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

/// The label of a use case that the SDK does not ship yet. The owner removes it when it ships.
pub const STATUS_PLANNED: &str = "Status: planned";

/// The sections of the page. `langbar` is the language picker widget.
pub fn sections(snips: &Snippets, langbar: &str) -> String {
    let default_row = snips
        .rows
        .iter()
        .find(|(id, _, _)| *id == DEFAULT_LANG)
        .map(|(_, _, p)| p.as_slice())
        .unwrap_or(&[]);
    let mut out = String::new();
    out.push_str("<link rel=\"stylesheet\" href=\"/storage-pages.css\">\n");
    out.push_str(
        "<section class=\"sp-section\" id=\"use-cases\" aria-labelledby=\"sp-usecases-heading\">\n\
         <div class=\"container\">\n\
         <h2 id=\"sp-usecases-heading\">Use cases</h2>\n",
    );
    out.push_str(&format!(
        "<div class=\"sp-langbar\" role=\"group\" aria-label=\"Programming language\">{langbar}</div>\n"
    ));
    for (i, case) in snips.cases.iter().enumerate() {
        let id = esc_html(&case.id);
        let code = default_row.get(i).map(String::as_str).unwrap_or("");
        out.push_str(&format!(
            "<article class=\"sp-case\" id=\"{id}\" aria-labelledby=\"sp-title-{id}\">\n\
             <div class=\"sp-case-head\"><h3 id=\"sp-title-{id}\">{title}</h3>\
             <span class=\"sp-status\">{status}</span></div>\n\
             <p>{text}</p>\n\
             <div class=\"sp-code\">\n\
             <div class=\"sp-code-bar\"><button type=\"button\" class=\"copy-btn sp-copy\" \
             data-target=\"sp-code-{id}\" aria-label=\"Copy the example: {title_attr}\">Copy</button></div>\n\
             <pre class=\"sp-pre\" tabindex=\"0\" role=\"group\" aria-labelledby=\"sp-title-{id}\">\
             <code id=\"sp-code-{id}\">{code}</code></pre>\n\
             </div>\n\
             </article>\n",
            title = esc_html(&case.title),
            title_attr = esc_html(&case.title),
            status = STATUS_PLANNED,
            text = esc_html(&case.text),
            code = esc_html(code),
        ));
    }
    out.push_str("<span id=\"sp-copy-status\" class=\"sp-sr\" role=\"status\" aria-live=\"polite\"></span>\n");
    out.push_str("</div>\n</section>\n");
    out.push_str(&format!(
        "<script type=\"application/json\" id=\"sp-snippets\">{}</script>\n",
        snippets_json(snips)
    ));
    out
}
