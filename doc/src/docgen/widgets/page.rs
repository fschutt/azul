//! The HTML of the widgets page.
//!
//! The page holds the cards with their pictures, grouped as `doc/widgets/groups.toml` says, and a
//! list of the groups to jump to. The code of a card is not in the page: `docs-widgets.js` fetches `widgets/snippets/<Class>.json` when the card comes near the
//! screen, so a page of 100 widgets in 30 languages stays small.

use std::fmt::Write as _;

use super::{
    events::Section,
    groups::{anchor, Group},
    render::Look,
    snippets::Language,
};
use crate::docgen::{azlin_page, get_language_picker_script, get_prism_script, AzlinPage, UI_PATH};

/// A picture of a card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShotRef {
    pub look: Look,
    /// The ground of the look, `#rrggbb`: the stage takes it behind the picture.
    pub ground: String,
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
    pub shots: Vec<ShotRef>,
    /// `Some(reason)` for a widget no binding can build: the card says so and has no picture.
    pub gap: Option<String>,
    /// `Some(reason)` for a widget that draws nothing in the page: the card says so instead of
    /// showing a picture.
    pub blank: Option<String>,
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

/// The one-line description of a widget, from its API docs; nothing when the docs have none.
fn summary_html(summary: &str) -> String {
    if summary.trim().is_empty() {
        String::new()
    } else {
        format!("        <p class=\"wg-sum\">{}</p>\n", inline(summary))
    }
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
        <h3 id="h-{class}"><a href="#w-{class}">{class}</a></h3>
        <a class="wg-api" href="{UI_PATH}/api/{version}#st.{class}" aria-label="{class} in the API reference">API reference</a>
{summary}      </header>
      <p class="wg-note">No picture and no code: {reason}</p>
    </article>
"##,
        summary = summary_html(&card.summary),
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
            r#"        <div class="wg-shot" data-look="{look}" style="background:{ground}"><img src="{UI_PATH}/{IMAGE_DIR}/{file}" width="{w}" height="{h}" loading="lazy" decoding="async" alt="{class} widget, {words}"></div>"#,
            look = s.look.name(),
            ground = esc(&s.ground),
            file = esc(&s.file),
            w = s.width,
            h = s.height,
            words = look_words(s.look),
        );
    }
    let stage = match &card.blank {
        Some(reason) => format!(
            "      <p class=\"wg-note\">No picture: {}</p>\n",
            inline(reason)
        ),
        None => format!("      <div class=\"wg-stage\">\n{shots}      </div>\n"),
    };
    format!(
        r##"    <article class="wg-card" id="w-{class}" data-name="{class}" data-class="{class}" aria-labelledby="h-{class}">
      <header class="wg-head">
        <h3 id="h-{class}"><a href="#w-{class}">{class}</a></h3>
        <a class="wg-api" href="{UI_PATH}/api/{version}#st.{class}" aria-label="{class} in the API reference">API reference</a>
{summary}      </header>
{stage}      <section class="wg-code" aria-label="{class} code"></section>
    </article>
"##,
        summary = summary_html(&card.summary),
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

/// The "Wiring up" section: its entry in the list of groups, and its HTML. Every event is its
/// name, a link to the API entry of each enum that has it, and the first sentence of its docs.
fn events_html(sections: &[Section], version: &str) -> (String, String) {
    let id = anchor("Wiring up");
    let mut nav = format!("          <li><a href=\"#{id}\">Wiring up</a>\n            <ul>\n");
    let mut body = format!(
        "          <section class=\"wg-group\" aria-labelledby=\"{id}\">\n            <h2 class=\"wg-group-title\" id=\"{id}\">Wiring up</h2>\n"
    );
    for s in sections {
        let sub = anchor(&format!("Wiring up {}", s.title));
        let _ = writeln!(
            nav,
            "              <li><a href=\"#{sub}\">{}</a></li>",
            esc(&s.title)
        );
        let _ = writeln!(
            body,
            "            <h3 class=\"wg-event-group\" id=\"{sub}\">{}</h3>\n            <ul class=\"wg-events\">",
            esc(&s.title)
        );
        for row in &s.rows {
            let mut scopes = String::new();
            for scope in &row.scopes {
                let _ = write!(
                    scopes,
                    "<a href=\"{UI_PATH}/api/{version}#st.{}\">{}</a> ",
                    scope.class,
                    esc(&scope.label)
                );
            }
            let doc = if row.doc.is_empty() {
                String::new()
            } else {
                format!("<span class=\"wg-ev-doc\">{}</span>", inline(&row.doc))
            };
            let _ = writeln!(
                body,
                "              <li><code class=\"wg-ev-name\">{}</code> <span class=\"wg-ev-scopes\">{}</span>{doc}</li>",
                esc(&row.name),
                scopes.trim_end()
            );
        }
        body.push_str("            </ul>\n");
    }
    nav.push_str("            </ul>\n          </li>\n");
    body.push_str("          </section>\n");
    (nav, body)
}

/// The whole page.
#[must_use]
pub fn page(
    cards: &[Card],
    groups: &[Group],
    events: &[Section],
    langs: &[Language],
    version: &str,
) -> String {
    let mut nav = String::new();
    let mut body = String::new();
    for g in groups {
        let id = anchor(&g.title);
        let _ = writeln!(
            nav,
            "          <li><a href=\"#{id}\">{}</a></li>",
            esc(&g.title)
        );
        let _ = writeln!(
            body,
            "          <section class=\"wg-group\" aria-labelledby=\"{id}\">\n            <h2 class=\"wg-group-title\" id=\"{id}\">{}</h2>\n            <div class=\"wg-grid\">",
            esc(&g.title)
        );
        for class in &g.widgets {
            if let Some(card) = cards.iter().find(|c| &c.class == class) {
                body.push_str(&card_html(card, version));
            }
        }
        body.push_str("            </div>\n          </section>\n");
    }
    let wiring = events_html(events, version);
    nav.push_str(&wiring.0);
    body.push_str(&wiring.1);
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
        <h1>Widgets</h1>
      </div>
    </section>
    <section class="docs-body">
      <div class="container">
        <div class="wg-toolbar">
          <div class="wg-style" role="group" aria-label="Style">
            <button type="button" data-style="flora" aria-pressed="true">Flora</button>
            <button type="button" data-style="flat" aria-pressed="false">Flat</button>
          </div>
        </div>
        <div class="wg-layout">
          <nav class="wg-nav" aria-label="Widget groups">
            <ul>
{nav}            </ul>
          </nav>
          <div class="wg-sections" id="wg" data-style="flora" data-snippets="{UI_PATH}/{SNIPPET_DIR}">
{body}          </div>
        </div>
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
