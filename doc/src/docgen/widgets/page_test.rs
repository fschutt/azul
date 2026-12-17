use super::{
    events::{bullets, Bullet, Filter, Section},
    groups::Group,
    page::{card_id, link_html, page, Card, ShotRef},
    related::Method,
    render::Look,
    snippets::Language,
};
use regex::Regex;

use crate::docgen::heading_scale_test as sheets;
use crate::docgen::language_button_html;
use crate::docgen::heading_scale_test::{rule_of, FLORA, WIDGETS};
use crate::docgen::test_support::lang;

const WIDGETS_JS: &str = include_str!("../../../templates/docs-widgets.js");

fn languages() -> Vec<Language> {
    vec![
        lang("c", "C", false),
        lang("cpp", "C++", false),
        lang("rust", "Rust", false),
        lang("xml", "XML", true),
        lang("json", "JSON", true),
    ]
}

fn card(class: &str) -> Card {
    Card {
        class: class.to_string(),
        summary: format!("The {class}."),
        shots: Vec::new(),
        gap: None,
        blank: Some("it draws nothing here".to_string()),
    }
}

fn the_page(events: &[Section]) -> String {
    let groups = vec![Group {
        title: "Basic controls".to_string(),
        widgets: vec!["Button".to_string(), "CheckBox".to_string()],
    }];
    page(
        &[card("Button"), card("CheckBox")],
        &groups,
        events,
        &languages(),
        &|class| format!("/ui/api/0.2.0#st.{class}"),
        None,
    )
}

/// The part of the page between the navigation and the footer: what the page itself says.
fn main_of(html: &str) -> &str {
    let start = html.find("<main").expect("a main element");
    let end = html.find("</main>").expect("the main element ends");
    &html[start..end]
}

fn filter(class: &str, variant: &str, doc: &str) -> Filter {
    Filter {
        class: class.to_string(),
        variant: variant.to_string(),
        doc: doc.to_string(),
    }
}

fn section(title: &str, filters: Vec<Filter>) -> Section {
    Section {
        title: title.to_string(),
        intro: None,
        bullets: bullets(filters),
    }
}

#[test]
fn the_language_buttons_are_the_ones_of_the_ui_page_and_the_formats_are_no_languages() {
    let page_html = the_page(&[]);
    let html = main_of(&page_html);
    for (id, name) in [("c", "C"), ("cpp", "C++"), ("rust", "Rust")] {
        assert!(
            html.contains(&language_button_html(id, name)),
            "{id} is the shared button"
        );
    }
    assert!(html.contains("<div class=\"tab-bar wg-lang\">"));
    for id in ["xml", "json"] {
        assert!(html.contains(&format!("data-format=\"{id}\"")));
        assert!(
            !html.contains(&format!("data-lang=\"{id}\"")),
            "{id} must not become the language of the site"
        );
    }
}

#[test]
fn a_group_without_events_has_no_heading_and_no_group_means_no_wiring_up_section() {
    let empty = Section {
        title: "Nothing here".to_string(),
        intro: None,
        bullets: Vec::<Bullet>::new(),
    };
    let page_html = the_page(&[
        empty.clone(),
        section(
            "Click",
            vec![filter("HoverEventFilter", "Click", "A click.")],
        ),
    ]);
    let html = main_of(&page_html);
    assert!(
        !html.contains("Nothing here"),
        "an empty group has no heading and no link"
    );
    assert!(html.contains("id=\"g-wiring-up-click\""));
    let page_html = the_page(&[empty]);
    let html = main_of(&page_html);
    assert!(!html.contains("Wiring up"), "no events, no section");
    assert!(!html.contains("<ul class=\"wg-events\">"));
}

/// The sidebar of a page, from its opening tag to its closing tag.
fn side_of(html: &str) -> &str {
    let start = html.find("<aside class=\"wg-side\"").expect("the sidebar");
    let end = start + html[start..].find("</aside>").expect("the sidebar ends");
    &html[start..end]
}

fn two_sections() -> [Section; 2] {
    [
        section(
            "Event filters",
            vec![filter("EventFilter", "Hover", "Fires while the `mouse` is over the element.")],
        ),
        section("Media", vec![filter("ExternalEventFilter", "Play", "Media playback started.")]),
    ]
}

#[test]
fn a_page_without_events_has_no_events_section_in_the_sidebar() {
    let page_html = the_page(&[]);
    let side = side_of(main_of(&page_html));
    assert!(side.contains(">Widgets<") && !side.contains(">Events<"), "{side}");
    assert_eq!(side.matches("<nav class=\"wg-nav\"").count(), 1);
}

fn method(name: &str, doc: &str, signature: &str) -> Method {
    Method {
        name: name.to_string(),
        doc: doc.to_string(),
        signature: signature.to_string(),
    }
}

/// A section with the events of `PenDown` and the methods under it.
fn pen_section() -> Section {
    let mut section = section(
        "Pen",
        vec![
            filter("HoverEventFilter", "PenDown", "The pen touched the element."),
            filter("HoverEventFilter", "PenUp", "The pen left the element."),
        ],
    );
    section.bullets[0].related_for = vec!["PenDown".to_string()];
    section.bullets[0].related = vec![
        method("get_pen_pressure", "Get current pen pressure (0.0 to 1.0) as `OptionF32`.", "(&self) -> OptionF32"),
        method("get_current_mouse_state", "", "(&self) -> MouseState"),
    ];
    section
}

#[test]
fn every_filter_name_is_a_link_to_its_variant_in_the_api_pages() {
    let page_html = the_page(&[section(
        "Click and pointer",
        vec![
            filter("HoverEventFilter", "MouseDown", "Any button pressed on the hovered element."),
            filter("HoverEventFilter", "LeftMouseDown", "Any button pressed on the hovered element."),
            filter("WindowEventFilter", "MouseDown", "Any button pressed on the hovered element."),
            filter("FocusEventFilter", "MouseDown", "Any button pressed on the focused element."),
        ],
    )]);
    let html = main_of(&page_html);
    // the first name in full, the next of the same enum short, a new enum in full again; each links to its own variant
    let bullet = "<li><a href=\"/ui/api/0.2.0#v.HoverEventFilter.MouseDown\"><code>HoverEventFilter::MouseDown</code></a>, \
                  <a href=\"/ui/api/0.2.0#v.HoverEventFilter.LeftMouseDown\"><code>::LeftMouseDown</code></a>, \
                  <a href=\"/ui/api/0.2.0#v.WindowEventFilter.MouseDown\"><code>WindowEventFilter::MouseDown</code></a>: \
                  Any button pressed on the hovered element.</li>";
    assert!(html.contains(bullet), "{html}");
    assert!(html.contains("<a href=\"/ui/api/0.2.0#v.FocusEventFilter.MouseDown\"><code>FocusEventFilter::MouseDown</code></a>"));
    // no name is plain text: every `<code>` of the list is inside a link
    let list = &html[html.find("<ul class=\"wg-events\">").unwrap()..];
    assert_eq!(list.matches("<code>").count(), list.matches("<a href=").count());
    // the link is built from the address of the enum, not typed: another address, another link
    let moved = page(
        &[card("Button")],
        &[Group { title: "Basic controls".to_string(), widgets: vec!["Button".to_string()] }],
        &[section("Click", vec![filter("HoverEventFilter", "Click", "A click.")])],
        &languages(),
        &|class| format!("/elsewhere/{class}/#st.{class}"),
        None,
    );
    assert!(moved.contains("<a href=\"/elsewhere/HoverEventFilter/#v.HoverEventFilter.Click\">"), "{moved}");
}

#[test]
fn the_methods_of_an_event_are_a_list_under_its_bullet_with_their_docs_and_links() {
    let page_html = the_page(&[pen_section()]);
    let html = main_of(&page_html);
    let (list_indent, item_indent) = (" ".repeat(16), " ".repeat(18));
    let bullet = format!(
        "<li><a href=\"/ui/api/0.2.0#v.HoverEventFilter.PenDown\"><code>HoverEventFilter::PenDown</code></a>: The pen touched the element.\n\
         {list_indent}<ul class=\"wg-related\" aria-label=\"CallbackInfo functions for PenDown\">\n\
         {item_indent}<li><a href=\"/ui/api/0.2.0#CallbackInfo.get_pen_pressure\"><code>CallbackInfo::get_pen_pressure</code></a>: Get current pen pressure (0.0 to 1.0) as <code>OptionF32</code>.</li>\n"
    );
    assert!(html.contains(&bullet), "{html}");
    // a method without a doc shows its signature and no sentence
    let bare = "<li><a href=\"/ui/api/0.2.0#CallbackInfo.get_current_mouse_state\"><code>CallbackInfo::get_current_mouse_state</code></a> \
                <code class=\"wg-sig\">(&amp;self) -&gt; MouseState</code></li>";
    assert!(html.contains(bare), "{html}");
    assert!(!html.contains("get_current_mouse_state</code></a>:"), "no made-up sentence");
    // the second bullet has no list
    let at = html.find("PenUp").unwrap();
    assert!(!html[at..].contains("wg-related"), "the bullet of PenUp has no methods");
    // the line under the heading says what the lists are, and only when there are lists
    assert!(html.contains("<p class=\"wg-events-note\">Under an event: the <code>CallbackInfo</code> functions that handle its data.</p>"));
    let none = the_page(&[section("Media", vec![filter("ExternalEventFilter", "Play", "Media playback started.")])]);
    assert!(!main_of(&none).contains("wg-events-note") && !main_of(&none).contains("wg-related"));
    assert!(!html.contains("<table"));
}

/// The size in px of the text of an element of the page, at a width, from the cascade of the three sheets of the page: the
/// chain is the element and what is above it in the page.
fn size_of(rules: &[sheets::Rule], chain: &[sheets::El], width: u32) -> f64 {
    let v = sheets::value(rules, chain, "font-size", width).unwrap_or_else(|| panic!("no size at {width}"));
    v.strip_suffix("px").unwrap_or_else(|| panic!("{v} is not in px")).parse().unwrap()
}

/// The elements above the note: the page of the widgets is a docs page.
fn above_the_note() -> Vec<sheets::El> {
    vec![
        sheets::el("html", &[], ""),
        sheets::el("body", &["docs"], ""),
        sheets::el("main", &[], "main-content"),
        sheets::el("section", &["docs-body"], ""),
        sheets::el("div", &["container", "wg-container"], ""),
    ]
}

fn gap_card(class: &str) -> Card {
    Card { gap: Some("no binding builds it".to_string()), blank: None, ..card(class) }
}

/// A page with a card of every kind: one that draws nothing, one with a picture, one that no binding builds.
fn the_page_of_every_kind_of_card() -> String {
    let groups = vec![
        Group { title: "Basic controls".to_string(), widgets: vec!["Button".to_string(), "CheckBox".to_string()] },
        Group { title: "Lists and tables".to_string(), widgets: vec!["DataTable".to_string()] },
    ];
    let mut picture = card("CheckBox");
    picture.blank = None;
    picture.shots = vec![ShotRef {
        look: Look { flora: true, dark: false },
        ground: "#ffffff".to_string(),
        file: "check_box.flora-light.png".to_string(),
        width: 120,
        height: 40,
    }];
    page(
        &[card("Button"), picture, gap_card("DataTable")],
        &groups,
        &[],
        &languages(),
        &|class| format!("/ui/api/0.2.0#st.{class}"),
        None,
    )
}

#[test]
fn every_card_has_one_id_and_one_control_that_names_its_widget_and_the_ids_of_the_page_are_unique() {
    let page_html = the_page_of_every_kind_of_card();
    let html = main_of(&page_html);
    let cards: Vec<&str> = html.split("<article ").skip(1).map(|a| &a[..a.find("</article>").expect("the card ends")]).collect();
    assert_eq!(cards.len(), 3);
    for (class, card) in ["Button", "CheckBox", "DataTable"].into_iter().zip(&cards) {
        let id = card_id(class);
        assert_eq!(id, format!("w-{class}"), "the anchor is `w-` and the name of the class");
        assert_eq!(card.matches(&format!(" id=\"{id}\"")).count(), 1, "{class}: one id");
        assert_eq!(card.matches("class=\"wg-link\"").count(), 1, "{class}: one control");
        // the control is a button of the header with the name of the widget, and the title of the card links to the same anchor
        let head = &card[card.find("<header").unwrap()..card.find("</header>").unwrap()];
        assert!(head.contains(&link_html(class)), "{class}: the control is in the header: {head}");
        assert_eq!(
            link_html(class),
            format!("<button type=\"button\" class=\"wg-link\" aria-label=\"Copy link to {class}\">Copy link</button>")
        );
        assert!(head.contains(&format!("<a href=\"#{id}\">{class}</a>")), "{class}: the title links to the card");
    }
    // no id twice on the page: not a card, not a heading, not a group
    let ids = Regex::new(r#"\sid="([^"]+)""#).unwrap();
    let mut seen = std::collections::BTreeSet::new();
    for c in ids.captures_iter(html) {
        assert!(seen.insert(c[1].to_string()), "the id `{}` is on the page twice", &c[1]);
    }
    for class in ["Button", "CheckBox", "DataTable"] {
        assert!(seen.contains(&card_id(class)) && seen.contains(&format!("h-{class}")), "{class}");
    }
    // a card of a widget that is not on the page has no control, and the page has no control that belongs to no card
    assert_eq!(html.matches("class=\"wg-link\"").count(), cards.len());
}

#[test]
fn the_id_of_a_card_depends_on_the_class_and_not_on_the_place_in_the_page() {
    let one = the_page_of_every_kind_of_card();
    let groups = vec![Group {
        title: "Everything".to_string(),
        widgets: vec!["DataTable".to_string(), "Button".to_string()],
    }];
    let other = page(
        &[gap_card("DataTable"), card("Button")],
        &groups,
        &[],
        &languages(),
        &|class| format!("/ui/api/0.2.0#st.{class}"),
        None,
    );
    for html in [&one, &other] {
        for id in ["w-Button", "w-DataTable"] {
            assert_eq!(main_of(html).matches(&format!(" id=\"{id}\"")).count(), 1, "{id}");
        }
    }
}

/// The elements above the control of a card: the card, its header.
fn above_the_link() -> Vec<sheets::El> {
    let mut chain = above_the_note();
    chain.extend([
        sheets::el("div", &["wg-layout"], ""),
        sheets::el("div", &["wg-sections"], "wg"),
        sheets::el("article", &["wg-card"], ""),
        sheets::el("header", &["wg-head"], ""),
        sheets::el("button", &["wg-link"], ""),
    ]);
    chain
}

