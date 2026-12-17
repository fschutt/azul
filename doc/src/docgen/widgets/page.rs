//! The HTML of the widgets page.
//!
//! The page holds the cards with their pictures, grouped as `doc/widgets/groups.toml` says. The
//! sidebar holds the one theme dropdown, the one language picker (the shared `.tab-bar` of the
//! site, plus the two formats of the definition) and the list of the groups to jump to. The code
//! of a card is not in the page: `docs-widgets.js` fetches `widgets/snippets/<Class>.json` when
//! the card comes near the screen, so a page of 100 widgets in 30 languages stays small.
//!
//! Every card is a link target, `/ui/widgets/#w-<Class>`, and has a button that copies that address
//! ([`card_id`], [`link_html`]).

use std::fmt::Write as _;

use super::{
    events::{Bullet, Section},
    groups::{anchor, Group},
    related::{self, Method},
    render::Look,
    snippets::Language,
};
use crate::docgen::{
    apidocs::{inside_entry, member_anchor, variant_anchor},
    azlin_page, get_language_picker_script, get_prism_script, language_button_html,
    language_picker_html, AzlinPage, UI_PATH,
};
use crate::docgen::example_block::esc;
use crate::docgen::docs_chrome::{self, Frame};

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

/// The themes of the page: the id and the name in the dropdown. The first is the one the page
/// opens with. The dropdown is built from this list, and the script reads its list of themes from
/// the dropdown, so a link such as `?theme=flat` is checked against this one list.
pub const THEMES: [(&str, &str); 2] = [("flora", "Flora"), ("flat", "Flat")];

/// The note at the top of the page, in the words of the owner.
pub const BUILDER_NOTE: &str = "Note: Copy the JSON definitions and get a live preview with code exporting in AzBuilder";

/// Where the Builder can be had and read about: the address of its releases page and of its page in the guide.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuilderLink {
    pub releases_href: String,
    pub guide_href: String,
}

/// The directory of the pictures below the site root of the docs.
pub const IMAGE_DIR: &str = "widgets/img";
/// The directory of the code files below the site root of the docs.
pub const SNIPPET_DIR: &str = "widgets/snippets";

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

/// The alternative text of a picture of a widget: the widget, the style and the theme, in the words of the reader's language.
fn shot_alt(class: &str, look: Look) -> String {
    let key = if look.dark { "wg-shot-alt-dark" } else { "wg-shot-alt-light" };
    crate::l10n::attr(key, &[("widget", class), ("style", if look.flora { "Flora" } else { "Flat" })])
}

/// A label that names a widget: `wg-api-label`, `wg-link-label` or `wg-code-label` of `doc/l10n/en/widgets.ftl`.
fn widget_label(key: &str, class: &str) -> String {
    crate::l10n::attr(key, &[("widget", class)])
}

/// The words on the button that copies the address of a card. Its accessible name adds the widget: `Copy link to Button`.
pub const LINK_LABEL: &str = "Copy link";

/// The id of a card, and so the anchor of its link: `w-` and the name of the api.json class. The name is unique in
/// api.json and does not depend on the order of the page, so a link to a card keeps working when cards move or new ones come.
#[must_use]
pub fn card_id(class: &str) -> String {
    format!("w-{class}")
}

/// The button of a card that copies its address. `docs-widgets.js` gives it to the shared copy function of the site.
#[must_use]
pub fn link_html(class: &str) -> String {
    format!(
        "<button type=\"button\" class=\"wg-link\" aria-label=\"{}\">{LINK_LABEL}</button>",
        widget_label("wg-link-label", class)
    )
}

fn gap_card_html(card: &Card, reason: &str, class_href: &dyn Fn(&str) -> String) -> String {
    let class = &card.class;
    let api = class_href(class);
    let id = card_id(class);
    format!(
        r##"    <article class="wg-card wg-gap" id="{id}" data-name="{class}" data-class="{class}" aria-labelledby="h-{class}">
      <header class="wg-head">
        <h3 id="h-{class}" data-i18n-code><a href="#{id}">{class}</a></h3>
        <a class="wg-api" href="{api}" aria-label="{api_label}">API reference</a>
        {link}
{summary}      </header>
      <p class="wg-note">No picture and no code: {reason}</p>
    </article>
"##,
        link = link_html(class),
        api_label = widget_label("wg-api-label", class),
        summary = summary_html(&card.summary),
        reason = inline(reason),
    )
}

fn card_html(card: &Card, class_href: &dyn Fn(&str) -> String) -> String {
    if let Some(reason) = &card.gap {
        return gap_card_html(card, reason, class_href);
    }
    let class = &card.class;
    let api = class_href(class);
    let id = card_id(class);
    let mut shots = String::new();
    for s in &card.shots {
        let _ = writeln!(
            shots,
            r#"        <div class="wg-shot" data-look="{look}" style="background:{ground}"><img src="{UI_PATH}/{IMAGE_DIR}/{file}" width="{w}" height="{h}" loading="lazy" decoding="async" alt="{alt}"></div>"#,
            look = s.look.name(),
            ground = esc(&s.ground),
            file = esc(&s.file),
            w = s.width,
            h = s.height,
            alt = shot_alt(class, s.look),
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
        r##"    <article class="wg-card" id="{id}" data-name="{class}" data-class="{class}" aria-labelledby="h-{class}">
      <header class="wg-head">
        <h3 id="h-{class}" data-i18n-code><a href="#{id}">{class}</a></h3>
        <a class="wg-api" href="{api}" aria-label="{api_label}">API reference</a>
        {link}
{summary}      </header>
{stage}      <section class="wg-code" aria-label="{code_label}"></section>
    </article>
"##,
        link = link_html(class),
        api_label = widget_label("wg-api-label", class),
        code_label = widget_label("wg-code-label", class),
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
            r#"{{"id":{},"name":{},"highlight":{},"dom":{},"format":{}}}"#,
            json_str(&l.id),
            json_str(&l.name),
            json_str(&l.highlight),
            l.dom,
            l.format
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

/// The address of a variant of an event enum in the API pages, from the address of the enum.
fn variant_href(class_href: &dyn Fn(&str) -> String, class: &str, variant: &str) -> String {
    inside_entry(&class_href(class), class, &variant_anchor(class, variant))
}

/// The address of a method of `CallbackInfo` in the API pages.
fn method_href(class_href: &dyn Fn(&str) -> String, name: &str) -> String {
    inside_entry(
        &class_href(related::CLASS),
        related::CLASS,
        &member_anchor(related::CLASS, name),
    )
}

/// One method under an event: its name as a link to the API entry, then its doc from api.json. A
/// method whose doc is missing shows its signature instead of a sentence.
fn method_html(m: &Method, class_href: &dyn Fn(&str) -> String) -> String {
    let tail = if m.has_no_doc() {
        format!(" <code class=\"wg-sig\">{}</code>", esc(&m.signature))
    } else {
        format!(": {}", inline(&m.doc))
    };
    format!(
        "                  <li><a href=\"{}\"><code>{}::{}</code></a>{tail}</li>\n",
        method_href(class_href, &m.name),
        related::CLASS,
        esc(&m.name),
    )
}

/// The methods of `CallbackInfo` under a bullet; nothing when the bullet has none.
fn related_html(bullet: &Bullet, class_href: &dyn Fn(&str) -> String) -> String {
    if bullet.related.is_empty() {
        return String::new();
    }
    let mut out = format!(
        "\n                <ul class=\"wg-related\" aria-label=\"{} functions for {}\">\n",
        related::CLASS,
        esc(&bullet.related_for.join(", "))
    );
    for m in &bullet.related {
        out.push_str(&method_html(m, class_href));
    }
    out.push_str("                </ul>\n              ");
    out
}

/// One bullet of the "Wiring up" section: the names of its filters, each a link to its variant in
/// the API reference, then the description they share, then the methods of `CallbackInfo` that
/// belong to them.
fn bullet_html(bullet: &Bullet, class_href: &dyn Fn(&str) -> String) -> String {
    let names: Vec<String> = bullet
        .names()
        .into_iter()
        .map(|name| {
            format!(
                "<a href=\"{}\"><code>{}</code></a>",
                variant_href(class_href, name.class, name.variant),
                esc(&name.text)
            )
        })
        .collect();
    let doc = if bullet.doc.is_empty() {
        String::new()
    } else {
        format!(": {}", inline(&bullet.doc))
    };
    format!(
        "              <li>{}{doc}{}</li>\n",
        names.join(", "),
        related_html(bullet, class_href)
    )
}

/// The line under "Wiring up" that says what the lists under the events are.
const RELATED_NOTE: &str = "Under an event: the `CallbackInfo` functions that handle its data.";

/// The "Wiring up" section: its entries for the "Events" list of the sidebar (one flat list, one entry
/// for each group of events), and its HTML. Every bullet is the event filters that share a
/// description, then the first sentence of their docs. A group without a bullet has no heading;
/// with no group at all there is no section.
fn events_html(sections: &[Section], class_href: &dyn Fn(&str) -> String) -> (String, String) {
    let sections: Vec<&Section> = sections.iter().filter(|s| !s.bullets.is_empty()).collect();
    if sections.is_empty() {
        return (String::new(), String::new());
    }
    let id = anchor("Wiring up");
    let mut nav = String::new();
    let mut body = format!(
        "          <section class=\"wg-group\" aria-labelledby=\"{id}\">\n            <h2 class=\"wg-group-title\" id=\"{id}\">Wiring up</h2>\n"
    );
    if sections
        .iter()
        .any(|s| s.bullets.iter().any(|b| !b.related.is_empty()))
    {
        let _ = writeln!(
            body,
            "            <p class=\"wg-events-note\">{}</p>",
            inline(RELATED_NOTE)
        );
    }
    for s in sections {
        let sub = anchor(&format!("Wiring up {}", s.title));
        let _ = writeln!(
            nav,
            "          <li><a href=\"#{sub}\">{}</a></li>",
            esc(&s.title)
        );
        let _ = writeln!(
            body,
            "            <h3 class=\"wg-event-group\" id=\"{sub}\">{}</h3>",
            esc(&s.title)
        );
        if let Some(intro) = &s.intro {
            let _ = writeln!(
                body,
                "            <p class=\"wg-event-intro\">{}</p>",
                inline(intro)
            );
        }
        body.push_str("            <ul class=\"wg-events\">\n");
        for bullet in &s.bullets {
            body.push_str(&bullet_html(bullet, class_href));
        }
        body.push_str("            </ul>\n");
    }
    body.push_str("          </section>\n");
    (nav, body)
}

/// The one language picker of the page: the shared `.tab-bar` of the site with its buttons (the
/// same markup as on `ui.html`), then the formats. A format button has no `data-lang`: the
/// language of the site stays as it is while XML or JSON shows.
fn picker_html(langs: &[Language]) -> String {
    let buttons: Vec<String> = langs
        .iter()
        .map(|l| {
            if l.format {
                format!(
                    "<button type=\"button\" data-format=\"{}\">{}</button>",
                    esc(&l.id),
                    esc(&l.name)
                )
            } else {
                language_button_html(&esc(&l.id), &esc(&l.name))
            }
        })
        .collect();
    language_picker_html(&buttons.join("\n    "), " wg-lang", "")
}

/// The one theme dropdown of the page, as wide as the sidebar. It is a `select` of the shared
/// `.tab-bar`, so it looks like the other dropdown of the picker. Its options are [`THEMES`].
fn theme_html() -> String {
    let options: String = THEMES
        .iter()
        .enumerate()
        .map(|(i, (id, name))| {
            format!(
                "              <option value=\"{id}\"{}>{name}</option>\n",
                if i == 0 { " selected" } else { "" }
            )
        })
        .collect();
    format!(
        "<p class=\"wg-side-label\"><label for=\"wg-theme\">Theme</label></p>\n          <div class=\"tab-bar wg-theme\">\n            <select id=\"wg-theme\">\n{options}            </select>\n          </div>"
    )
}

/// One list of the sidebar: its label (a paragraph like "Theme" and "Language") and the flat list of links
/// under it, in a `nav` that the label names.
fn side_list_html(id: &str, label: &str, items: &str) -> String {
    format!(
        "          <p class=\"wg-side-label\" id=\"{id}\">{label}</p>\n          <nav class=\"wg-nav\" aria-labelledby=\"{id}\">\n            <ul>\n{items}            </ul>\n          </nav>\n"
    )
}

/// The note at the top of the page: one line in the size of the text of the page, and under it the buttons of the
/// pages of the apps in their row (`app-actions`): the primary one downloads the Builder, the other one opens its page in
/// the guide.
fn builder_note_html(builder: &BuilderLink) -> String {
    format!(
        "        <div class=\"wg-top-note\" id=\"wg-builder-note\">\n          <p class=\"wg-top-note-text\">{BUILDER_NOTE}</p>\n          <p class=\"app-actions\"><a class=\"btn btn-primary\" href=\"{releases}\">Download</a><a class=\"btn btn-secondary\" href=\"{guide}\">AzBuilder Guide</a></p>\n        </div>\n",
        releases = esc(&builder.releases_href),
        guide = esc(&builder.guide_href),
    )
}

/// The whole page.
#[must_use]
pub fn page(
    cards: &[Card],
    groups: &[Group],
    events: &[Section],
    langs: &[Language],
    class_href: &dyn Fn(&str) -> String,
    builder: Option<&BuilderLink>,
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
            "          <section class=\"wg-group\" aria-labelledby=\"{id}\">\n            <h2 class=\"wg-group-title\" id=\"{id}\">{}</h2>\n            <div class=\"wg-grid masonry masonry-wide\">",
            esc(&g.title)
        );
        for class in &g.widgets {
            if let Some(card) = cards.iter().find(|c| &c.class == class) {
                body.push_str(&card_html(card, class_href));
            }
        }
        body.push_str("            </div>\n          </section>\n");
    }
    let (events_nav, events_body) = events_html(events, class_href);
    body.push_str(&events_body);
    // The sidebar has two lists, each with a label like "Theme" and "Language": the groups of widgets,
    // and the groups of events. Each is flat. A page without events has no second list.
    let mut lists = side_list_html("wg-side-widgets", "Widgets", &nav);
    if !events_nav.is_empty() {
        lists.push_str(&side_list_html("wg-side-events", "Events", &events_nav));
    }
    let css = crate::live_templates::template!("docs-widgets.css");
    let js = crate::live_templates::template!("docs-widgets.js");
    let inner = format!(
        r##"{note}        <div class="wg-layout">
          <aside class="wg-side" aria-label="Theme, language, widgets and events">
          {theme}
          <p class="wg-side-label">Language</p>
          {picker}
{lists}          </aside>
          <div class="wg-sections" id="wg" data-style="{default_theme}" data-snippets="{UI_PATH}/{SNIPPET_DIR}">
{body}          </div>
        </div>
"##,
        note = builder.map(builder_note_html).unwrap_or_default(),
        theme = theme_html(),
        default_theme = THEMES[0].0,
        picker = picker_html(langs),
    );
    let frame = Frame { container_class: Some("wg-container"), ..Frame::default() };
    let main_html = format!(
        "{}\n    <script type=\"application/json\" id=\"wg-langs\">{}</script>\n    <script>{js}</script>",
        docs_chrome::sections("Widgets", &frame, &inner),
        languages_json(langs),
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
