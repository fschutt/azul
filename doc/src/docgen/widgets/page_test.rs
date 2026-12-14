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
    for css in [WIDGETS] {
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
            "Event filters",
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
        "<li><a href=\"/ui/api/0.2.0#v.EventFilter.Hover\"><code>EventFilter::Hover</code></a>, \
                 <a href=\"/ui/api/0.2.0#v.EventFilter.Window\"><code>::Window</code></a>: \
                 Fires while the <code>mouse</code> is over the element.</li>";
    assert!(
        html.contains(hover),
        "the shared description is one bullet:\n{html}"
    );
    let focus =
        "<li><a href=\"/ui/api/0.2.0#v.EventFilter.Focus\"><code>EventFilter::Focus</code></a>: \
                 Fires while the element is focused.</li>";
    assert!(html.contains(focus));
    // The order of the table: the bullet of the first filter stays first.
    assert!(html.find(hover).expect("bullet") < html.find(focus).expect("bullet"));
    assert_eq!(html.matches("<li><a href=\"/ui/api/0.2.0#v.").count(), 3);
    // The names wrap on a phone: no sideways scrolling, no fixed column widths.
    let css = WIDGETS;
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
    assert!(events.contains("href=\"#g-wiring-up-event-filters\">Event filters</a>"));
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
    let css = WIDGETS;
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
    let css = WIDGETS;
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
fn the_group_title_is_event_filters_and_one_sentence_stands_under_it() {
    let mut first = section(
        "Event filters",
        vec![filter("EventFilter", "Hover", "Fires while the mouse is over the element.")],
    );
    first.intro = Some("The outer variant sets the scope, the inner enum names the event: `MouseDown` is a hover event.".to_string());
    let page_html = the_page(&[first]);
    let html = main_of(&page_html);
    assert!(!html.contains("Where it fires"));
    let heading = "<h3 class=\"wg-event-group\" id=\"g-wiring-up-event-filters\">Event filters</h3>\n            \
                   <p class=\"wg-event-intro\">The outer variant sets the scope, the inner enum names the event: \
                   <code>MouseDown</code> is a hover event.</p>\n            <ul class=\"wg-events\">";
    assert!(html.contains(heading), "heading, sentence, list:\n{html}");
    // a group without a sentence has none
    let page_html = the_page(&[section("Media", vec![filter("ExternalEventFilter", "Play", "Media playback started.")])]);
    assert!(!main_of(&page_html).contains("wg-event-intro"));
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

#[test]
fn the_lists_of_methods_wrap_on_a_phone_and_look_like_the_rest_of_the_events() {
    let css = WIDGETS;
    assert!(rule_of(css, ".wg-related {").contains("padding: 0 0 0 1.4em"));
    assert!(rule_of(css, ".wg-related li {").contains("font-size: 14px"));
    assert!(css.contains(".wg-related code,\n.wg-sig {\n    overflow-wrap: anywhere;"));
    assert!(rule_of(css, ".wg-event-intro").contains("font-size: 15px"));
    assert!(rule_of(css, ".wg-events a code {").contains("color: inherit"));
    assert!(!css.contains("white-space: nowrap"), "nothing of the events is kept on one line");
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

#[test]
fn the_text_of_the_note_at_the_top_is_the_size_of_the_text_of_the_page_at_every_width_and_cannot_shrink_again() {
    let mut rules = sheets::rules_of(sheets::FLORA);
    rules.extend(sheets::rules_of(sheets::DOCS));
    rules.extend(sheets::rules_of(sheets::WIDGETS));
    let mut note = above_the_note();
    note.extend([sheets::el("div", &["wg-top-note"], "wg-builder-note"), sheets::el("p", &["wg-top-note-text"], "")]);
    let mut small_note = above_the_note();
    small_note.push(sheets::el("p", &["wg-note"], ""));
    let body = &above_the_note()[..2];
    for width in sheets::WIDTHS {
        // the size of the text of the page is the size of the body: `--fl-text`
        let text = size_of(&rules, body, width);
        let size = size_of(&rules, &note, width);
        assert!(size >= 16.0, "the text of the note is {size}px at {width}px, less than 1rem");
        assert!(size >= text, "the text of the note is {size}px at {width}px, the text of the page {text}px");
        assert!(size > size_of(&rules, &small_note, width), "at {width}px the note is as small as the small notes");
    }
    assert_eq!(size_of(&rules, &note, sheets::PHONE), 20.0, "the phone preset, written out");
    // the size comes from the one reading size of the site and is stated in the rule of the text: no px of its own
    let text_rule = rule_of(WIDGETS, ".wg-top-note-text {");
    assert!(text_rule.contains("font-size: var(--fl-text)"), "{text_rule}");
    // the box has room before the page and nothing else: no card, no table, no clipboard
    let box_rule = rule_of(WIDGETS, ".wg-top-note {");
    assert!(box_rule.contains("margin: 0 0 28px") && !box_rule.contains("background") && !box_rule.contains("font-size"), "{box_rule}");
    // the buttons are the buttons of the app pages at their size: this sheet restyles none of them
    assert!(!WIDGETS.contains(".btn") && !WIDGETS.contains(".app-actions"), "the sheet of the page changes the buttons");
    // the rule of the old 15 px note went with the old sentence
    assert!(!WIDGETS.contains("wg-note wg-top-note"));
    assert!(rule_of(WIDGETS, ".wg-top-note-text {").contains("line-height: 1.4"));
    // the small note style stays for the cards
    assert!(rule_of(WIDGETS, ".wg-note {").contains("font-size: 14px"));
    let page_html = the_page(&[]);
    assert!(!main_of(&page_html).contains("wg-builder-note"), "a page built without a Builder link has no note");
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

#[test]
fn the_control_is_a_finger_high_on_a_phone_in_the_colors_of_the_site_and_keeps_the_focus_ring() {
    let mut rules = sheets::rules_of(sheets::FLORA);
    rules.extend(sheets::rules_of(sheets::DOCS));
    rules.extend(sheets::rules_of(sheets::WIDGETS));
    let chain = above_the_link();
    for width in sheets::WIDTHS {
        let height = sheets::value(&rules, &chain, "min-height", width);
        if width <= 640 {
            assert_eq!(height.as_deref(), Some("44px"), "the control at {width}px");
        } else {
            assert_eq!(height, None, "the control at {width}px is a line of text");
        }
    }
    // the colors are the tokens of the site, so the dark theme follows: no color of its own
    let rule = rule_of(WIDGETS, ".wg-link {");
    for (property, token) in [("color", "var(--fl-ink)"), ("border", "1px solid var(--fl-bd)"), ("border-radius", "var(--fl-r)")] {
        assert!(rule.contains(&format!("{property}: {token}")), "{rule}");
    }
    for literal in ["#", "rgb", "hsl"] {
        assert!(!rule.contains(literal), "the control has a color of its own: {rule}");
    }
    assert!(rule_of(WIDGETS, ".wg-link:hover {").contains("var(--fl-acc)"));
    assert!(rule_of(WIDGETS, ".wg-card:target {").contains("var(--fl-acc)"), "the card that a link points to is marked");
    // it is a button of the page: the keyboard reaches it and it shows the ring of the other controls
    assert!(WIDGETS.contains(".wg-link:focus-visible,"));
    assert!(rule_of(WIDGETS, ".wg-side select:focus-visible,").contains("outline: 2px solid var(--fl-acc)"));
    // the label does not change the width of the button: it says Copy link, then Copied!
    assert!(rule.contains("min-width: 7em"), "{rule}");
    // the header wraps, so the control cannot push a card wider than the screen
    assert!(rule_of(WIDGETS, ".wg-head {").contains("flex-wrap: wrap"));
}

#[test]
fn a_link_to_a_card_lands_below_the_strip_by_the_scroll_padding_of_the_page_and_no_card_has_an_offset_of_its_own() {
    // The jump to `#w-<Class>` stops at the strip because of the rule of the root; a card states no offset (the test of the sheets
    // forbids `scroll-margin`), so the cards, the headings and the groups all land the same way.
    let rules = sheets::rules_of(sheets::FLORA);
    for width in sheets::WIDTHS {
        let padding = sheets::value(&rules, &[sheets::el("html", &[], "")], "scroll-padding-top", width).expect("scroll padding on the root");
        assert!(padding.contains("var(--fl-header-h)"), "{padding}");
    }
    assert!(!WIDGETS.contains("scroll-margin") && !WIDGETS.contains("scroll-padding"));
    // the script puts the card back at the top with the browser's own jump, which takes that padding
    assert!(WIDGETS_JS.contains("wanted.scrollIntoView({ behavior: 'auto', block: 'start' })"));
}
