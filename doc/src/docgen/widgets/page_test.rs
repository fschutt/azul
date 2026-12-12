use super::{
    events::{bullets, Bullet, Filter, Section},
    groups::Group,
    page::{page, Card},
    snippets::Language,
};
use crate::docgen::language_button_html;

/// The text of the rule of `css` that starts with `selector` (up to its closing brace).
fn rule_of<'a>(css: &'a str, selector: &str) -> &'a str {
    let start = css
        .find(selector)
        .unwrap_or_else(|| panic!("the stylesheet has no rule {selector}"));
    let end = css[start..].find('}').expect("the rule ends");
    &css[start..start + end]
}

const FLORA: &str = include_str!("../../../templates/flora.css");
const WIDGETS_CSS: &str = include_str!("../../../templates/docs-widgets.css");
const WIDGETS_JS: &str = include_str!("../../../templates/docs-widgets.js");

fn lang(id: &str, name: &str, format: bool) -> Language {
    Language {
        id: id.to_string(),
        name: name.to_string(),
        highlight: id.to_string(),
        dom: true,
        format,
        note: String::new(),
    }
}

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
        bullets: bullets(filters),
    }
}

#[test]
fn the_page_has_one_theme_dropdown_and_one_language_picker_and_both_are_in_the_sidebar() {
    let page_html = the_page(&[]);
    let html = main_of(&page_html);
    assert_eq!(
        html.matches("<select").count(),
        1,
        "one dropdown on the page"
    );
    assert_eq!(html.matches("id=\"wg-theme\"").count(), 1);
    assert!(html.contains("<option value=\"flora\" selected>Flora</option>"));
    assert!(html.contains("<option value=\"flat\">Flat</option>"));
    assert_eq!(
        html.matches("class=\"lang-grid\"").count(),
        1,
        "one language picker on the page"
    );
    let side = html.find("<aside class=\"wg-side\"").expect("the sidebar");
    let theme = html.find("<select").expect("the dropdown");
    let picker = html.find("class=\"lang-grid\"").expect("the picker");
    let nav = html
        .find("<nav class=\"wg-nav\"")
        .expect("the list of groups");
    let sections = html.find("class=\"wg-sections\"").expect("the sections");
    assert!(
        side < theme && theme < picker && picker < nav && nav < sections,
        "the sidebar holds the theme, then the language, then the widgets"
    );
    // No card repeats a selector.
    let cards_end = html
        .find("<script type=\"application/json\"")
        .expect("the languages");
    let cards = &html[sections..cards_end];
    for needle in [
        "<select",
        "lang-grid",
        "tab-bar",
        "data-lang",
        "wg-tabs",
        "wg-toolbar",
    ] {
        assert!(!cards.contains(needle), "the cards hold `{needle}`");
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
fn the_selected_language_takes_its_border_from_the_shared_rules_not_from_the_page() {
    // The gold border of the selected language is one rule of flora.css.
    let rule = rule_of(FLORA, ".lang-grid button.active {");
    assert!(
        rule.contains("var(--fl-leaf-a) border-box"),
        "the gold leaf: {rule}"
    );
    // The page loads that sheet, and has no rule for the picker of its own.
    assert!(the_page(&[]).contains("href='/flora.css'"));
    for css in [WIDGETS_CSS] {
        for needle in [
            ".lang-grid",
            ".tab-bar",
            ".wg-tabs",
            ".wg-toolbar",
            ".wg-style",
        ] {
            assert!(
                !css.contains(needle),
                "docs-widgets.css has a rule for `{needle}`"
            );
        }
    }
    // The script does not build a bar of languages in a card.
    for needle in ["lang-grid", "wg-tabs", "role', 'tab'"] {
        assert!(
            !WIDGETS_JS.contains(needle),
            "docs-widgets.js builds `{needle}`"
        );
    }
}

#[test]
fn the_wiring_up_section_is_a_bullet_list_of_code_spans_with_no_table() {
    let events = [
        section(
            "Where it fires",
            vec![
                filter(
                    "EventFilter",
                    "Hover",
                    "Fires while the `mouse` is over the element.",
                ),
                filter(
                    "EventFilter",
                    "Focus",
                    "Fires while the element is focused.",
                ),
                filter(
                    "EventFilter",
                    "Window",
                    "Fires while the `mouse` is over the element.",
                ),
            ],
        ),
        section(
            "Media",
            vec![filter(
                "ExternalEventFilter",
                "Play",
                "Media playback started.",
            )],
        ),
    ];
    let page_html = the_page(&events);
    let html = main_of(&page_html);
    assert!(
        !html.contains("<table") && !html.contains("<tr>"),
        "no table markup"
    );
    assert!(html.contains("<ul class=\"wg-events\">"));
    let hover =
        "<li><a href=\"/ui/api/0.2.0#st.EventFilter\"><code>EventFilter::Hover</code></a>, \
                 <a href=\"/ui/api/0.2.0#st.EventFilter\"><code>::Window</code></a>: \
                 Fires while the <code>mouse</code> is over the element.</li>";
    assert!(
        html.contains(hover),
        "the shared description is one bullet:\n{html}"
    );
    let focus =
        "<li><a href=\"/ui/api/0.2.0#st.EventFilter\"><code>EventFilter::Focus</code></a>: \
                 Fires while the element is focused.</li>";
    assert!(html.contains(focus));
    // The order of the table: the bullet of the first filter stays first.
    assert!(html.find(hover).expect("bullet") < html.find(focus).expect("bullet"));
    assert_eq!(html.matches("<li><a href=\"/ui/api/0.2.0#st.").count(), 3);
    // The names wrap on a phone: no sideways scrolling, no fixed column widths.
    let css = WIDGETS_CSS;
    assert!(rule_of(css, ".wg-events code {").contains("overflow-wrap: anywhere"));
    assert!(rule_of(css, ".wg-events li {").contains("overflow-wrap: anywhere"));
    for needle in [
        "wg-ev-name",
        "wg-ev-scopes",
        "min-width: 11em",
        "min-width: 12em",
    ] {
        assert!(!css.contains(needle), "the old columns are gone: {needle}");
    }
    assert!(html.contains("href=\"#g-wiring-up-media\""));
}

#[test]
fn a_group_without_events_has_no_heading_and_no_group_means_no_wiring_up_section() {
    let empty = Section {
        title: "Nothing here".to_string(),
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
            "Where it fires",
            vec![filter("EventFilter", "Hover", "Fires while the `mouse` is over the element.")],
        ),
        section("Media", vec![filter("ExternalEventFilter", "Play", "Media playback started.")]),
    ]
}

#[test]
fn the_sidebar_has_widgets_and_events_as_two_sections_after_the_theme_and_the_language() {
    let page_html = the_page(&two_sections());
    let html = main_of(&page_html);
    let side = side_of(html);
    let at = |needle: &str| side.find(needle).unwrap_or_else(|| panic!("`{needle}` is not in the sidebar:\n{side}"));
    // the order of the sidebar: Theme, Language, Widgets, Events
    assert!(at(">Theme<") < at(">Language<") && at(">Language<") < at(">Widgets<") && at(">Widgets<") < at(">Events<"), "{side}");
    // each of the two is a label like the first two, with its own list under it, in its own navigation
    assert_eq!(side.matches("<nav class=\"wg-nav\"").count(), 2, "two lists");
    for (id, label) in [("wg-side-widgets", "Widgets"), ("wg-side-events", "Events")] {
        assert!(side.contains(&format!("<p class=\"wg-side-label\" id=\"{id}\">{label}</p>")), "{id}");
        assert!(side.contains(&format!("<nav class=\"wg-nav\" aria-labelledby=\"{id}\">")), "{id}");
    }
    // the widgets list holds the groups of the widgets, the events list the groups of the events
    let events_at = at(">Events<");
    let (widgets, events) = (&side[at(">Widgets<")..events_at], &side[events_at..]);
    assert!(widgets.contains("href=\"#g-basic-controls\">Basic controls</a>"));
    assert!(!widgets.contains("g-wiring-up"), "no event in the list of the widgets: {widgets}");
    assert!(events.contains("href=\"#g-wiring-up-where-it-fires\">Where it fires</a>"));
    assert!(events.contains("href=\"#g-wiring-up-media\">Media</a>"));
    assert!(!events.contains("g-basic-controls"), "no widget group in the list of the events: {events}");
    // flat: no list inside a list, no tree, and no entry that holds a list
    assert_eq!(side.matches("<ul>").count(), 2, "one list for each section, none inside another: {side}");
    assert!(!side.contains("</li>\n            <ul>") && !side.contains("<li><a href=\"#g-wiring-up\">"), "{side}");
    // every link of the sidebar goes to a heading of the page
    for part in side.split("href=\"#").skip(1) {
        let id = &part[..part.find('"').unwrap()];
        assert!(html.contains(&format!("id=\"{id}\"")), "the link #{id} has no target");
    }
}

#[test]
fn a_page_without_events_has_no_events_section_in_the_sidebar() {
    let page_html = the_page(&[]);
    let side = side_of(main_of(&page_html));
    assert!(side.contains(">Widgets<") && !side.contains(">Events<"), "{side}");
    assert_eq!(side.matches("<nav class=\"wg-nav\"").count(), 1);
}

#[test]
fn the_sidebar_lists_are_flat_and_keep_the_hover_and_the_keyboard_focus_of_their_links() {
    let css = WIDGETS_CSS;
    assert!(!css.contains(".wg-nav ul ul"), "no rule for a list inside a list");
    assert!(rule_of(css, ".wg-nav a:hover {").contains("border-left-color: var(--fl-acc)"));
    assert!(rule_of(css, ".wg-nav a:focus-visible {").contains("outline: 2px solid var(--fl-acc)"));
    // the links are links: the keyboard reaches them with Tab and follows them with Enter, and the script handles no key of the sidebar
    assert!(!WIDGETS_JS.contains("keydown") || !WIDGETS_JS.contains("wg-nav"), "the script leaves the keys of the sidebar to the browser");
}

#[test]
fn the_cards_of_every_group_are_a_masonry_with_no_height_of_their_own() {
    let page_html = the_page(&[]);
    let html = main_of(&page_html);
    assert_eq!(html.matches("<div class=\"wg-grid masonry masonry-wide\">").count(), 1, "the grid of the group is a masonry of up to three columns");
    assert!(!html.contains("class=\"wg-grid\""));
    let css = WIDGETS_CSS;
    for selector in [".wg-grid {", ".wg-card {", ".wg-stage {", ".wg-pane", ".wg-code"] {
        let Some(at) = css.find(selector) else { continue };
        let rule = &css[at..at + css[at..].find('}').unwrap()];
        for forbidden in ["grid-template", "grid-auto-rows", "align-items: stretch", "min-height", "\n    height:", " height:", "grid-row"] {
            assert!(!rule.contains(forbidden), "{selector} has `{forbidden}`: {rule}");
        }
    }
    assert!(!css.contains("display: grid") || css.find("display: grid").unwrap() > css.find(".wg-layout {").unwrap(), "the group grid is no CSS grid");
    // the card may scroll its code (max-height of the code only), never stretch to a row
    assert!(rule_of(css, ".wg-card .wg-pre {").contains("max-height: 340px"));
}
