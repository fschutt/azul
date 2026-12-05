//! The HTML of the widgets page.
//!
//! The page holds the cards with their pictures and their XML. The code of a card is not in the
//! page: `docs-widgets.js` fetches `widgets/snippets/<Class>.json` when the card comes near the
//! screen, so a page of 100 widgets in 30 languages stays small.

use std::fmt::Write as _;

use super::{render::Look, snippets::Language};
use crate::docgen::{
    azlin_page, get_language_picker_script, get_prism_script, AzlinPage, HTML_ROOT,
};

/// A picture of a card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShotRef {
    pub look: Look,
    /// The file name below `widgets/img/`.
    pub file: String,
    /// The size in CSS pixels.
    pub width: u32,
    pub height: u32,
}

/// Everything the page shows of one widget.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub class: String,
    pub summary: String,
    /// The documented XML instance.
    pub xml: String,
    /// How many fields the XML lists.
    pub fields: usize,
    /// How many builder methods only code can call.
    pub code_only: usize,
    pub shots: Vec<ShotRef>,
    /// `Some(reason)` for a widget no binding can build: the card says so and has no picture.
    pub gap: Option<String>,
}

/// The directory of the pictures below the site root of the docs.
pub const IMAGE_DIR: &str = "widgets/img";
/// The directory of the code files below the site root of the docs.
pub const SNIPPET_DIR: &str = "widgets/snippets";

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

/// Escapes `s` and turns the `code` spans of the API docs into `<code>`.
fn inline(s: &str) -> String {
    let mut out = String::new();
    for (i, part) in s.split('`').enumerate() {
        if i % 2 == 1 {
            let _ = write!(out, "<code>{}</code>", esc(part));
        } else {
            out.push_str(&esc(part));
        }
    }
    out
}

fn look_words(look: Look) -> String {
    format!(
        "{} style, {} theme",
        if look.flora { "Flora" } else { "Flat" },
        if look.dark { "dark" } else { "light" }
    )
}

fn gap_card_html(card: &Card, reason: &str, version: &str) -> String {
    let class = &card.class;
    format!(
        r##"    <article class="wg-card wg-gap" id="w-{class}" data-name="{class}" data-class="{class}" aria-labelledby="h-{class}">
      <header class="wg-head">
        <h2 id="h-{class}"><a href="#w-{class}">{class}</a></h2>
        <a class="wg-api" href="{HTML_ROOT}/api/{version}#st.{class}" aria-label="{class} in the API reference">API reference</a>
        <p class="wg-sum">{summary}</p>
      </header>
      <p class="wg-note">No picture and no code yet. {reason}</p>
    </article>
"##,
        summary = inline(&card.summary),
        reason = inline(reason),
    )
}

fn card_html(card: &Card, version: &str) -> String {
    if let Some(reason) = &card.gap {
        return gap_card_html(card, reason, version);
    }
    let class = &card.class;
    let mut shots = String::new();
    for s in &card.shots {
        let _ = writeln!(
            shots,
            r#"        <img class="wg-shot" data-look="{look}" src="{HTML_ROOT}/{IMAGE_DIR}/{file}" width="{w}" height="{h}" loading="lazy" decoding="async" alt="{class} widget, {words}">"#,
            look = s.look.name(),
            file = esc(&s.file),
            w = s.width,
            h = s.height,
            words = look_words(s.look),
        );
    }
    let more = if card.code_only == 0 {
        String::new()
    } else {
        format!(
            r#"      <p class="wg-more">{n} more builder {methods} take callbacks, styles, or nested values. Call {them} from code. See the <a href="{HTML_ROOT}/api/{version}#st.{class}">API reference</a>.</p>
"#,
            n = card.code_only,
            methods = if card.code_only == 1 {
                "method"
            } else {
                "methods"
            },
            them = if card.code_only == 1 { "it" } else { "them" },
        )
    };
    format!(
        r##"    <article class="wg-card" id="w-{class}" data-name="{class}" data-class="{class}" aria-labelledby="h-{class}">
      <header class="wg-head">
        <h2 id="h-{class}"><a href="#w-{class}">{class}</a></h2>
        <a class="wg-api" href="{HTML_ROOT}/api/{version}#st.{class}" aria-label="{class} in the API reference">API reference</a>
        <p class="wg-sum">{summary}</p>
      </header>
      <div class="wg-stage">
{shots}      </div>
      <section class="wg-code" aria-label="{class} code"><p class="wg-note">The code loads when the card comes into view.</p></section>
      <details class="wg-xml">
        <summary>XML definition with {fields} {customizations}</summary>
        <div class="wg-pane"><pre class="wg-pre" tabindex="0"><code class="language-markup">{xml}</code></pre></div>
      </details>
{more}    </article>
"##,
        summary = inline(&card.summary),
        fields = card.fields,
        customizations = if card.fields == 1 {
            "customization"
        } else {
            "customizations"
        },
        xml = esc(&card.xml),
    )
}

/// The language list the script reads.
fn languages_json(langs: &[Language]) -> String {
    let mut out = String::from("[");
    for (i, l) in langs.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        let _ = write!(
            out,
            r#"{{"id":{},"name":{},"highlight":{},"dom":{}}}"#,
            json_str(&l.id),
            json_str(&l.name),
            json_str(&l.highlight),
            l.dom
        );
    }
    out.push(']');
    out
}

fn json_str(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '<' => out.push_str("\\u003c"),
            '\n' => out.push_str("\\n"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The whole page.
#[must_use]
pub fn page(cards: &[Card], langs: &[Language], version: &str) -> String {
    let mut index = String::new();
    let mut body = String::new();
    for c in cards {
        let _ = writeln!(
            index,
            r##"          <li><a href="#w-{0}">{0}</a></li>"##,
            c.class
        );
        body.push_str(&card_html(c, version));
    }
    let n = cards.len();
    let css = crate::live_templates::get(
        "docs-widgets.css",
        include_str!("../../../templates/docs-widgets.css"),
    );
    let js = crate::live_templates::get(
        "docs-widgets.js",
        include_str!("../../../templates/docs-widgets.js"),
    );
    let main_html = format!(
        r##"    <section class="docs-hero">
      <div class="container">
        <p class="docs-eyebrow">UI Framework</p>
        <h1>Widgets</h1>
        <p class="docs-lede wg-intro">Every widget of the UI framework, drawn by the CPU renderer of the engine. Pick a style and a language once. The page remembers both.</p>
      </div>
    </section>
    <section class="docs-body">
      <div class="container">
        <div class="wg-toolbar" role="group" aria-label="Page options">
          <span class="wg-label" id="wg-style-label">Style</span>
          <div class="wg-style" role="group" aria-labelledby="wg-style-label">
            <button type="button" data-style="flora" aria-pressed="true">Flora</button>
            <button type="button" data-style="flat" aria-pressed="false">Flat</button>
          </div>
          <label for="wg-filter">Filter</label>
          <input id="wg-filter" type="search" placeholder="Name of a widget" autocomplete="off">
          <span id="wg-count" role="status">{n} widgets</span>
        </div>
        <details class="wg-index">
          <summary>All {n} widgets</summary>
          <ul>
{index}          </ul>
        </details>
        <div class="wg-grid" id="wg" data-style="flora" data-snippets="{HTML_ROOT}/{SNIPPET_DIR}">
{body}        </div>
        <p class="wg-foot">The pictures come from the CPU renderer of the engine. The code comes from the XML definition of each widget, printed by the code generators of the framework. Neither is written by hand.</p>
      </div>
    </section>
    <script type="application/json" id="wg-langs">{langs_json}</script>
    <script>{js}</script>"##,
        langs_json = languages_json(langs),
    );
    azlin_page(
        &AzlinPage {
            title: "Widgets - Azul UI Framework".to_string(),
            active_nav: "",
            head_extra: format!("{}\n{}", get_language_picker_script(), get_prism_script()),
            page_css: Some(css.into_owned()),
            main_html,
        },
        false,
    )
}
