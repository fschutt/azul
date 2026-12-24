//! The sidebar's DOM: its three states, the rows and the rail, the foot (help, status pies, toggle),
//! the keyboard stop, and what every part reports.

use azul_core::dom::TabIndex;

use super::*;

// ---- helpers ----

fn has_class(dom: &Dom, class: &str) -> bool {
    dom.root
        .get_ids_and_classes()
        .as_ref()
        .iter()
        .any(|c| c.as_class() == Some(class))
}

fn collect<'a>(dom: &'a Dom, class: &str, out: &mut Vec<&'a Dom>) {
    if has_class(dom, class) {
        out.push(dom);
    }
    for child in dom.children.as_ref() {
        collect(child, class, out);
    }
}

fn all<'a>(dom: &'a Dom, class: &str) -> Vec<&'a Dom> {
    let mut v = Vec::new();
    collect(dom, class, &mut v);
    v
}

fn first<'a>(dom: &'a Dom, class: &str) -> Option<&'a Dom> {
    all(dom, class).into_iter().next()
}

/// Whether the node has a `background` of its own at rest (a wash under the pointer is a state, not a fill).
fn rests_on_a_background(dom: &Dom) -> bool {
    use azul_css::props::property::CssPropertyType;
    dom.root.style.iter_inline_properties().any(|(property, when)| {
        when.as_ref().is_empty()
            && matches!(property.get_type(), CssPropertyType::BackgroundContent | CssPropertyType::BackgroundColor)
    })
}

/// Whether the node has a `background` declaration that PARSED: `background: currentColor` is no value the CSS parser knows, the
/// declaration was dropped and the mark it was written for (a grip) was not there.
fn paints_a_background(dom: &Dom) -> bool {
    use azul_css::props::property::CssPropertyType;
    dom.root.style.iter_inline_properties().any(|(property, _)| {
        matches!(property.get_type(), CssPropertyType::BackgroundContent | CssPropertyType::BackgroundColor)
    })
}

fn texts(dom: &Dom, out: &mut Vec<String>) {
    if let azul_core::dom::NodeType::Text(t) = dom.root.get_node_type() {
        out.push(t.as_ref().as_str().to_string());
    }
    for child in dom.children.as_ref() {
        texts(child, out);
    }
}

fn text_of(dom: &Dom) -> String {
    let mut v = Vec::new();
    texts(dom, &mut v);
    v.join(" ")
}

/// The event a node's click reports (its callback's carrier, read without a window).
fn click_event(dom: &Dom) -> Option<SidebarEvent> {
    dom.root.get_callbacks().as_ref().iter().find_map(|cb| {
        let mut data = cb.refany.clone();
        data.downcast_ref::<PartRef>().map(|p| p.event)
    })
}

fn name_of(dom: &Dom) -> String {
    dom.root
        .get_accessibility_info()
        .and_then(|a| a.accessibility_name.as_ref().map(|n| n.as_str().to_string()))
        .unwrap_or_default()
}

fn mail() -> Sidebar {
    let favourites = SidebarSection::create(AzString::from("Favourites"))
        .with_row(SidebarRow::create(AzString::from("All")).with_icon(AzString::from("inbox")).with_tag(1))
        .with_row(
            SidebarRow::create(AzString::from("Flagged"))
                .with_icon(AzString::from("flag"))
                .with_badge(AzString::from("329"))
                .with_tag(2),
        );
    let account = SidebarSection::create(AzString::from("Outlook"))
        .with_row(
            SidebarRow::create(AzString::from("Inbox"))
                .with_icon(AzString::from("inbox"))
                .with_selected(true)
                .with_tag(3),
        )
        .with_row(
            SidebarRow::create(AzString::from("Archive"))
                .with_icon(AzString::from("archive"))
                .with_disclosure(false)
                .with_tag(4),
        )
        .with_row(SidebarRow::create(AzString::from("2026")).with_depth(1).with_tag(5));
    Sidebar::create()
        .with_section(favourites)
        .with_section(account)
        .with_form(FormFactor::Desktop)
}

fn foot_names(dom: &Dom) -> Vec<String> {
    first(dom, SIDEBAR_FOOT_CLASS)
        .map(|foot| {
            foot.children
                .as_ref()
                .iter()
                .map(|c| {
                    if has_class(c, SIDEBAR_HELP_CLASS) {
                        "help".to_string()
                    } else if has_class(c, SIDEBAR_TOGGLE_CLASS) {
                        "toggle".to_string()
                    } else {
                        "status".to_string()
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

// ---- the states ----

#[test]
fn a_new_sidebar_is_the_icon_rail() {
    let sb = Sidebar::create();
    assert_eq!(sb.state, SidebarState::Rail);
    let dom = sb.dom();
    assert!(has_class(&dom, SIDEBAR_CLASS));
    assert!(has_class(&dom, SIDEBAR_RAIL_CLASS));
    assert!(!has_class(&dom, SIDEBAR_EXPANDED_CLASS));
}

#[test]
fn the_rail_has_a_button_for_each_top_level_row_with_an_icon() {
    let dom = mail().with_state(SidebarState::Rail).dom();
    // All, Flagged, Inbox, Archive have icons; "2026" is nested and has none
    assert_eq!(all(&dom, SIDEBAR_BUTTON_CLASS).len(), 4);
    assert!(all(&dom, SIDEBAR_ROW_CLASS).is_empty(), "no expanded rows in the rail");
    assert!(all(&dom, SIDEBAR_SECTION_CLASS).is_empty(), "no section titles in the rail");
}

#[test]
fn the_rail_has_no_hairline() {
    let dom = mail().with_state(SidebarState::Rail).dom();
    assert_eq!(all(&dom, SIDEBAR_RULE_CLASS).len(), 0);
}

#[test]
fn a_row_can_opt_out_of_the_rail() {
    let section = SidebarSection::create(AzString::from("S"))
        .with_row(SidebarRow::create(AzString::from("A")).with_icon(AzString::from("inbox")))
        .with_row(SidebarRow::create(AzString::from("B")).with_icon(AzString::from("flag")).with_in_rail(false));
    let dom = Sidebar::create().with_section(section).with_form(FormFactor::Desktop).dom();
    assert_eq!(all(&dom, SIDEBAR_BUTTON_CLASS).len(), 1);
}

#[test]
fn a_rail_button_is_named_by_its_tooltip_or_its_label_for_a_screen_reader() {
    let section = SidebarSection::create(AzString::from("S"))
        .with_row(SidebarRow::create(AzString::from("Inbox")).with_icon(AzString::from("inbox")))
        .with_row(
            SidebarRow::create(AzString::from("Flg"))
                .with_icon(AzString::from("flag"))
                .with_tooltip(AzString::from("Flagged messages")),
        );
    let dom = Sidebar::create().with_section(section).with_form(FormFactor::Desktop).dom();
    let names: Vec<String> = all(&dom, SIDEBAR_BUTTON_CLASS).into_iter().map(name_of).collect();
    assert_eq!(names, vec!["Inbox".to_string(), "Flagged messages".to_string()]);
}

#[test]
fn the_expanded_sidebar_shows_the_titles_and_every_row_of_an_open_section() {
    let dom = mail().with_state(SidebarState::Expanded).dom();
    assert!(has_class(&dom, SIDEBAR_EXPANDED_CLASS));
    assert_eq!(all(&dom, SIDEBAR_SECTION_CLASS).len(), 2);
    assert_eq!(all(&dom, SIDEBAR_ROW_CLASS).len(), 5);
    assert!(all(&dom, SIDEBAR_BUTTON_CLASS).is_empty(), "no rail buttons when expanded");
    let said = text_of(&dom);
    for word in ["Favourites", "Outlook", "Inbox", "Flagged", "329", "Archive", "2026"] {
        assert!(said.contains(word), "{word} is on the sidebar: {said}");
    }
}

#[test]
fn a_collapsed_section_hides_its_rows_but_the_rows_after_it_keep_their_places() {
    let hidden = SidebarSection::create(AzString::from("Hidden"))
        .with_collapsible(false)
        .with_row(SidebarRow::create(AzString::from("one")))
        .with_row(SidebarRow::create(AzString::from("two")));
    let shown = SidebarSection::create(AzString::from("Shown"))
        .with_row(SidebarRow::create(AzString::from("three")).with_tag(33));
    let dom = Sidebar::create()
        .with_section(hidden)
        .with_section(shown)
        .with_state(SidebarState::Expanded)
        .with_form(FormFactor::Desktop)
        .dom();
    let rows = all(&dom, SIDEBAR_ROW_CLASS);
    assert_eq!(rows.len(), 1, "the closed section's rows are not built");
    let ev = click_event(rows[0]).expect("the row reports");
    assert_eq!(ev.kind, SidebarEventKind::RowClicked);
    assert_eq!(ev.index, 2, "the two hidden rows still count, so the index is the app's own");
    assert_eq!(ev.tag, 33);
}

#[test]
fn a_collapsible_section_title_reports_the_opposite_open_state() {
    let section = SidebarSection::create(AzString::from("Mailboxes"))
        .with_collapsible(true)
        .with_row(SidebarRow::create(AzString::from("a")));
    let dom = Sidebar::create()
        .with_section(section)
        .with_state(SidebarState::Expanded)
        .with_form(FormFactor::Desktop)
        .dom();
    let title = first(&dom, SIDEBAR_SECTION_CLASS).expect("a title");
    let ev = click_event(title).expect("a collapsible title reports");
    assert_eq!(ev.kind, SidebarEventKind::SectionToggled);
    assert_eq!(ev.index, 0);
    assert!(!ev.expand, "it is open now, so the click asks to close it");
}

#[test]
fn a_title_that_does_not_collapse_reports_nothing() {
    let dom = mail().with_state(SidebarState::Expanded).dom();
    let title = first(&dom, SIDEBAR_SECTION_CLASS).expect("a title");
    assert!(click_event(title).is_none());
}

#[test]
fn a_section_without_a_title_has_no_title_row() {
    let section = SidebarSection::create(AzString::from("")).with_row(SidebarRow::create(AzString::from("a")));
    let dom = Sidebar::create()
        .with_section(section)
        .with_state(SidebarState::Expanded)
        .with_form(FormFactor::Desktop)
        .dom();
    assert!(all(&dom, SIDEBAR_SECTION_CLASS).is_empty());
    assert_eq!(all(&dom, SIDEBAR_ROW_CLASS).len(), 1);
}

// ---- rows ----

#[test]
fn the_selected_row_is_marked_for_the_eye_and_for_a_screen_reader() {
    let dom = mail().with_state(SidebarState::Expanded).dom();
    let selected = all(&dom, SIDEBAR_SELECTED_CLASS);
    assert_eq!(selected.len(), 1);
    assert!(text_of(selected[0]).contains("Inbox"));
    let states = &selected[0].root.get_accessibility_info().expect("an a11y info").states;
    assert!(states.as_ref().contains(&AccessibilityState::Selected));
    let others = all(&dom, SIDEBAR_ROW_CLASS);
    assert!(others.len() > 1);
    for row in others.iter().filter(|r| !has_class(r, SIDEBAR_SELECTED_CLASS)) {
        let states = &row.root.get_accessibility_info().expect("an a11y info").states;
        assert!(
            states.as_ref().contains(&AccessibilityState::Unselected),
            "a row that is not selected is told as not selected"
        );
        assert!(!states.as_ref().contains(&AccessibilityState::Selected));
    }
}

/// Whether the node has an inline `box-shadow` at rest: the bar of a face that is lit.
fn rests_on_a_bar(dom: &Dom) -> bool {
    use azul_css::props::property::CssPropertyType;
    dom.root.style.iter_inline_properties().any(|(property, when)| {
        when.as_ref().is_empty()
            && matches!(
                property.get_type(),
                CssPropertyType::BoxShadowLeft
                    | CssPropertyType::BoxShadowRight
                    | CssPropertyType::BoxShadowTop
                    | CssPropertyType::BoxShadowBottom
            )
    })
}

/// The inline `color` the node has at rest, as CSS text.
fn rests_in_color(dom: &Dom) -> Option<String> {
    use azul_css::props::property::CssProperty;
    dom.root.style.iter_inline_properties().find_map(|(property, when)| match property {
        CssProperty::TextColor(value) if when.as_ref().is_empty() => value.get_property().map(|c| c.inner.to_hash()),
        _ => None,
    })
}

#[test]
fn the_shown_row_of_the_rail_is_lit_by_its_color_alone() {
    let dom = mail().with_state(SidebarState::Rail).dom();
    let buttons = all(&dom, SIDEBAR_BUTTON_CLASS);
    let (shown, others): (Vec<_>, Vec<_>) = buttons.into_iter().partition(|b| has_class(b, SIDEBAR_SELECTED_CLASS));
    assert_eq!(shown.len(), 1);
    assert!(!rests_on_a_bar(shown[0]), "the shown row has no bar at the window's edge");
    assert!(!rests_on_a_background(shown[0]), "and it has no fill");
    assert!(others.iter().all(|b| !rests_on_a_bar(b)), "a row that is not shown has none");
    let lit = rests_in_color(shown[0]).expect("the shown row sets its ink");
    assert!(others.iter().all(|b| rests_in_color(b).as_deref() != Some(lit.as_str())), "the others rest in the quiet ink");
}

#[test]
fn the_rows_are_one_tab_stop_the_selected_row() {
    let dom = mail().with_state(SidebarState::Expanded).dom();
    let stops: Vec<usize> = all(&dom, SIDEBAR_ROW_CLASS)
        .iter()
        .enumerate()
        .filter(|(_, r)| r.root.get_tab_index() == Some(TabIndex::Auto))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(stops, vec![2], "only the selected row (the third) is a Tab stop");
}

#[test]
fn with_nothing_selected_the_first_row_is_the_tab_stop() {
    let section = SidebarSection::create(AzString::from("S"))
        .with_row(SidebarRow::create(AzString::from("a")))
        .with_row(SidebarRow::create(AzString::from("b")));
    let dom = Sidebar::create()
        .with_section(section)
        .with_state(SidebarState::Expanded)
        .with_form(FormFactor::Desktop)
        .dom();
    let rows = all(&dom, SIDEBAR_ROW_CLASS);
    assert_eq!(rows[0].root.get_tab_index(), Some(TabIndex::Auto));
    assert_eq!(rows[1].root.get_tab_index(), Some(TabIndex::NoKeyboardFocus));
}

#[test]
fn a_tree_row_has_a_disclosure_triangle_that_asks_for_the_other_state() {
    let dom = mail().with_state(SidebarState::Expanded).dom();
    let triangles = all(&dom, SIDEBAR_DISCLOSURE_CLASS);
    assert_eq!(triangles.len(), 1, "only Archive has children");
    let ev = click_event(triangles[0]).expect("the triangle reports");
    assert_eq!(ev.kind, SidebarEventKind::RowToggled);
    assert_eq!((ev.index, ev.tag), (3, 4));
    assert!(ev.expand, "Archive is closed, so a click asks to open it");
}

/// "Archive" with its triangle and its brothers without one have their icons under each other, the rows below
/// it step in from it, and a list without a triangle stands where it stood.
#[test]
fn the_rows_beside_a_triangle_keep_its_room() {
    let row = |name: &str, depth: usize, parent: bool| {
        let row = SidebarRow::create(AzString::from(name)).with_depth(depth);
        if parent { row.with_disclosure(true) } else { row }
    };
    let rows = [
        row("Home", 0, true),
        row("Archive", 1, true),
        row("2025", 2, false),
        row("Code", 1, false),
        row("Shared", 0, false),
    ];
    assert_eq!(levels_with_a_triangle(&rows), [true; 5], "a row under one with a triangle never stands further out than it");
    assert_eq!(levels_with_a_triangle(&[row("Inbox", 0, false), row("Drafts", 0, false)]), [false, false]);
    let mut section = SidebarSection::create(AzString::from("S"));
    for row in rows {
        section = section.with_row(row);
    }
    let dom = Sidebar::create()
        .with_section(section)
        .with_state(SidebarState::Expanded)
        .with_form(FormFactor::Desktop)
        .dom();
    assert_eq!(all(&dom, SIDEBAR_DISCLOSURE_CLASS).len(), 2);
    assert_eq!(all(&dom, SIDEBAR_DISCLOSURE_ROOM_CLASS).len(), 3, "2025, Code and Shared");
}

#[test]
fn an_open_tree_row_asks_to_close() {
    let section = SidebarSection::create(AzString::from("S"))
        .with_row(SidebarRow::create(AzString::from("Folder")).with_disclosure(true));
    let dom = Sidebar::create()
        .with_section(section)
        .with_state(SidebarState::Expanded)
        .with_form(FormFactor::Desktop)
        .dom();
    let t = first(&dom, SIDEBAR_DISCLOSURE_CLASS).expect("a triangle");
    assert!(!click_event(t).expect("reports").expand);
}

#[test]
fn a_row_reports_its_place_and_its_tag() {
    let dom = mail().with_state(SidebarState::Expanded).dom();
    let rows = all(&dom, SIDEBAR_ROW_CLASS);
    let ev = click_event(rows[1]).expect("a row reports");
    assert_eq!(ev.kind, SidebarEventKind::RowClicked);
    assert_eq!((ev.index, ev.tag), (1, 2));
    assert_eq!(ev.state, SidebarState::Expanded);
}

#[test]
fn a_rail_button_reports_the_same_event_as_its_row() {
    let dom = mail().with_state(SidebarState::Rail).dom();
    let buttons = all(&dom, SIDEBAR_BUTTON_CLASS);
    let ev = click_event(buttons[1]).expect("a button reports");
    assert_eq!(ev.kind, SidebarEventKind::RowClicked);
    assert_eq!((ev.index, ev.tag), (1, 2));
}

#[test]
fn rows_past_the_limit_are_dropped_and_what_is_kept_is_the_first() {
    let rows: Vec<SidebarRow> = (0..MAX_ROWS + 10)
        .map(|i| SidebarRow::create(AzString::from(format!("row {i}"))).with_tag(i))
        .collect();
    let section = SidebarSection::create(AzString::from("big")).with_rows(SidebarRowVec::from_vec(rows));
    let (sections, _) = limited(alloc::vec![section], Vec::new());
    let kept = sections[0].rows.as_ref();
    assert_eq!(kept.len(), MAX_ROWS);
    assert_eq!(kept[0].tag, 0);
    assert_eq!(kept[MAX_ROWS - 1].tag, MAX_ROWS - 1);
}

#[test]
fn the_limit_counts_across_the_sections() {
    let make = |n: usize| {
        SidebarSection::create(AzString::from("s")).with_rows(SidebarRowVec::from_vec(
            (0..n).map(|_| SidebarRow::create(AzString::from("r"))).collect(),
        ))
    };
    let (sections, _) = limited(alloc::vec![make(MAX_ROWS - 1), make(10)], Vec::new());
    let total: usize = sections.iter().map(|s| s.rows.as_ref().len()).sum();
    assert_eq!(total, MAX_ROWS);
    assert_eq!(sections[1].rows.as_ref().len(), 1);
}

#[test]
fn more_status_pies_than_the_foot_has_room_for_are_dropped() {
    let statuses: Vec<SidebarStatus> = (0..MAX_STATUSES + 3)
        .map(|i| SidebarStatus::create(AzString::from(format!("s{i}")), 0.5, PieTone::Accent))
        .collect();
    let (_, kept) = limited(Vec::new(), statuses);
    assert_eq!(kept.len(), MAX_STATUSES);
}

#[test]
fn a_row_nested_deeper_than_the_limit_is_still_built() {
    let section = SidebarSection::create(AzString::from("S"))
        .with_row(SidebarRow::create(AzString::from("deep")).with_depth(MAX_DEPTH + 100));
    let dom = Sidebar::create()
        .with_section(section)
        .with_state(SidebarState::Expanded)
        .with_form(FormFactor::Desktop)
        .dom();
    assert_eq!(all(&dom, SIDEBAR_ROW_CLASS).len(), 1);
}

#[test]
fn a_checked_row_shows_a_check_box_before_its_icon() {
    let section = SidebarSection::create(AzString::from("Calendars"))
        .with_row(SidebarRow::create(AzString::from("Product")).with_mark(SidebarRowMark::Checked))
        .with_row(SidebarRow::create(AzString::from("Events")).with_mark(SidebarRowMark::Unchecked));
    let dom = Sidebar::create()
        .with_section(section)
        .with_state(SidebarState::Expanded)
        .with_form(FormFactor::Desktop)
        .dom();
    let rows = all(&dom, SIDEBAR_ROW_CLASS);
    let icon_of = |row: &Dom| -> String {
        row.children
            .as_ref()
            .iter()
            .find_map(|c| match c.root.get_node_type() {
                azul_core::dom::NodeType::Icon(name) => Some(name.as_ref().as_str().to_string()),
                _ => None,
            })
            .unwrap_or_default()
    };
    assert_eq!(icon_of(rows[0]), "check_box");
    assert_eq!(icon_of(rows[1]), "check_box_outline_blank");
}

// ---- the foot ----

fn with_foot() -> Sidebar {
    mail()
        .with_help(AzString::from("Help"))
        .with_status(SidebarStatus::create(AzString::from("Sync"), 0.82, PieTone::Busy).with_text(AzString::from("82 %")))
        .with_status(SidebarStatus::create(AzString::from("Drive"), 0.64, PieTone::Accent).with_text(AzString::from("64 % full")))
}

#[test]
fn the_foot_is_help_then_the_status_pies_then_the_toggle_in_the_rail() {
    let dom = with_foot().with_state(SidebarState::Rail).dom();
    assert_eq!(foot_names(&dom), vec!["help", "status", "status", "toggle"]);
}

#[test]
fn the_foot_is_the_same_order_expanded_and_the_toggle_is_still_last() {
    let dom = with_foot().with_state(SidebarState::Expanded).dom();
    assert_eq!(foot_names(&dom), vec!["help", "status", "status", "toggle"]);
}

#[test]
fn a_sidebar_without_help_or_statuses_has_only_the_toggle() {
    let dom = mail().with_state(SidebarState::Rail).dom();
    assert_eq!(foot_names(&dom), vec!["toggle"]);
}

#[test]
fn the_toggle_asks_for_the_other_state() {
    let rail = mail().with_state(SidebarState::Rail).dom();
    let ev = click_event(first(&rail, SIDEBAR_TOGGLE_CLASS).expect("a toggle")).expect("reports");
    assert_eq!((ev.kind, ev.state), (SidebarEventKind::StateChanged, SidebarState::Expanded));
    let open = mail().with_state(SidebarState::Expanded).dom();
    let ev = click_event(first(&open, SIDEBAR_TOGGLE_CLASS).expect("a toggle")).expect("reports");
    assert_eq!((ev.kind, ev.state), (SidebarEventKind::StateChanged, SidebarState::Rail));
}

#[test]
fn the_toggle_visits_the_handle_only_when_the_sidebar_asks_for_it() {
    let dom = mail().with_state(SidebarState::Rail).with_handle_in_cycle(true).dom();
    let ev = click_event(first(&dom, SIDEBAR_TOGGLE_CLASS).expect("a toggle")).expect("reports");
    assert_eq!(ev.state, SidebarState::Handle);
    assert_eq!(mail().toggled_state(), SidebarState::Expanded);
}

#[test]
fn the_help_row_reports_help() {
    let dom = with_foot().with_state(SidebarState::Expanded).dom();
    let ev = click_event(first(&dom, SIDEBAR_HELP_CLASS).expect("a help row")).expect("reports");
    assert_eq!(ev.kind, SidebarEventKind::HelpClicked);
}

#[test]
fn a_status_is_a_named_button_with_its_text_in_the_name() {
    let dom = with_foot().with_state(SidebarState::Rail).dom();
    let names: Vec<String> = all(&dom, SIDEBAR_STATUS_CLASS).into_iter().map(name_of).collect();
    assert_eq!(names, vec!["Sync, 82 %".to_string(), "Drive, 64 % full".to_string()]);
}

#[test]
fn the_expanded_status_row_shows_its_label_and_its_text() {
    let dom = with_foot().with_state(SidebarState::Expanded).dom();
    let row = first(&dom, SIDEBAR_STATUS_CLASS).expect("a status row");
    let said = text_of(row);
    assert!(said.contains("Sync") && said.contains("82 %"), "{said}");
    let rail = with_foot().with_state(SidebarState::Rail).dom();
    let button = first(&rail, SIDEBAR_STATUS_CLASS).expect("a status button");
    assert!(text_of(button).is_empty(), "the rail's pie has no text");
}

#[test]
fn a_status_has_a_popover_with_a_title_and_a_line_of_detail() {
    let status = SidebarStatus::create(AzString::from("Drive"), 0.64, PieTone::Accent)
        .with_text(AzString::from("64 %"))
        .with_detail(AzString::from("64 GB of 100 GB used"));
    let dom = Sidebar::create().with_status(status).with_form(FormFactor::Desktop).dom();
    let popover = first(&dom, SIDEBAR_POPOVER_CLASS).expect("the default popover is in the tree");
    assert!(text_of(popover).contains("64 GB of 100 GB used"), "the line of detail is the content");
    // the title is the dialog's own: it is the heading and the name of the popover for assistive technology
    let title = first(&dom, "__azul-native-dialog-title").expect("the dialog's title");
    assert!(text_of(title).contains("Drive, 64 %"), "{}", text_of(title));
}

#[test]
fn a_status_can_bring_its_own_popover_content() {
    let own = Dom::create_div().with_id(AzString::from("own-popover"));
    let status = SidebarStatus::create(AzString::from("Sync"), 0.3, PieTone::Busy).with_popover(own);
    let dom = Sidebar::create().with_status(status).with_form(FormFactor::Desktop).dom();
    assert!(first(&dom, SIDEBAR_POPOVER_CLASS).is_none(), "the app's content replaces the default");
    fn has_id(dom: &Dom, id: &str) -> bool {
        dom.root.get_ids_and_classes().as_ref().iter().any(|c| c.as_id() == Some(id))
            || dom.children.as_ref().iter().any(|c| has_id(c, id))
    }
    assert!(has_id(&dom, "own-popover"));
}

// ---- the handle ----

#[test]
fn the_handle_is_a_grab_pill_and_a_click_on_it_asks_for_the_rail() {
    let dom = mail().with_state(SidebarState::Handle).dom();
    assert!(has_class(&dom, SIDEBAR_HANDLE_CLASS));
    assert!(first(&dom, SIDEBAR_GRAB_CLASS).is_some());
    assert!(all(&dom, SIDEBAR_BUTTON_CLASS).is_empty() && all(&dom, SIDEBAR_ROW_CLASS).is_empty());
    let target = dom.children.as_ref().first().expect("the strip");
    let ev = click_event(target).expect("the strip reports");
    assert_eq!((ev.kind, ev.state), (SidebarEventKind::StateChanged, SidebarState::Rail));
}

#[test]
fn the_handle_column_is_16_px() {
    let col = mail().with_state(SidebarState::Handle).column();
    assert!((col.px - 16.0).abs() < 0.001);
}

// ---- form factor, window controls, surface ----

#[test]
fn the_phone_drawer_is_a_share_of_the_frame_its_bar_takes_no_width_and_the_desktops_rail_is_18() {
    let drawer = mail().with_form(FormFactor::Phone).with_state(SidebarState::Expanded).column();
    assert!((drawer.percent - 76.0).abs() < 0.001 && (drawer.max_px - 360.0).abs() < 0.001);
    let rail = mail().with_form(FormFactor::Phone).with_state(SidebarState::Rail).column();
    assert!(rail.px.abs() < 0.001);
    let desktop = mail().with_form(FormFactor::Desktop).with_state(SidebarState::Rail).column();
    assert!((desktop.px - 18.0).abs() < 0.001);
    let dom = mail().with_form(FormFactor::Phone).dom();
    assert!(has_class(&dom, SIDEBAR_PHONE_CLASS));
}

#[test]
fn a_phone_row_is_a_finger_tall_and_a_desktop_row_is_not() {
    let phone = Ctx {
        edge: Edge::Left,
        state: SidebarState::Expanded,
        phone: true,
        touch: true,
        look: SidebarSurface::Theme.look(),
        on_event: OptionSidebarOnEvent::None,
        closed: ClosedSidebar::Bar,
        stop: 0,
    };
    assert!((phone.row_h() - 44.0).abs() < 0.001 && (phone.slot_h() - 48.0).abs() < 0.001);
    let desktop = Ctx { phone: false, touch: false, ..phone };
    assert!((desktop.row_h() - 28.0).abs() < 0.001 && (desktop.slot_h() - 30.0).abs() < 0.001);
}

#[test]
fn the_band_for_the_window_controls_is_there_only_when_they_are_at_the_left() {
    let with = mail().with_window_controls(78.0, 28.0).dom();
    assert!(first(&with, SIDEBAR_CONTROLS_CLASS).is_some());
    let without = mail().with_window_controls(0.0, 28.0).dom();
    assert!(first(&without, SIDEBAR_CONTROLS_CLASS).is_none());
    let none = mail().dom();
    assert!(first(&none, SIDEBAR_CONTROLS_CLASS).is_none());
}

#[test]
fn the_rail_is_18_wide_with_or_without_window_controls_they_overhang_it() {
    let col = mail().with_state(SidebarState::Rail).with_window_controls(78.0, 28.0).column();
    assert!((col.px - 18.0).abs() < 0.001);
    let plain = mail().with_state(SidebarState::Rail).column();
    assert!((plain.px - 18.0).abs() < 0.001);
}

#[test]
fn the_surface_paints_the_theme_ground_or_a_material_or_nothing() {
    assert!(SidebarSurface::Theme.root_css().contains("system:sidebar-background"));
    assert!(SidebarSurface::Leather.root_css().contains("builtin(leather)"));
    assert!(SidebarSurface::BlueJeans.root_css().contains("builtin(bluejeans)"));
    assert!(SidebarSurface::Aluminium.root_css().contains("builtin(aluminium)"));
    assert!(SidebarSurface::Vellum.root_css().contains("builtin(vellum-leaf)"));
    assert!(!SidebarSurface::Inherit.root_css().contains("background"));
}

#[test]
fn the_sidebar_is_a_named_landmark() {
    let dom = mail().with_label(AzString::from("Folders")).dom();
    assert_eq!(name_of(&dom), "Folders");
    assert_eq!(dom.root.get_node_type(), &azul_core::dom::NodeType::Nav);
}

#[test]
fn the_default_sidebar_is_empty_and_builds() {
    let dom = Sidebar::default().dom();
    assert!(has_class(&dom, SIDEBAR_CLASS));
    assert_eq!(foot_names(&dom), vec!["toggle"]);
}

#[test]
fn the_header_slot_is_in_the_expanded_sidebar_and_dropped_from_the_rail() {
    let header = Dom::create_div().with_id(AzString::from("account"));
    let expanded = mail().with_header(header.clone()).with_state(SidebarState::Expanded).dom();
    fn has_id(dom: &Dom, id: &str) -> bool {
        dom.root.get_ids_and_classes().as_ref().iter().any(|c| c.as_id() == Some(id))
            || dom.children.as_ref().iter().any(|c| has_id(c, id))
    }
    assert!(has_id(&expanded, "account"));
    let rail = mail().with_header(header).with_state(SidebarState::Rail).dom();
    assert!(!has_id(&rail, "account"));
}

#[test]
fn swap_with_default_leaves_an_empty_sidebar_and_returns_the_old_one() {
    let mut sb = mail();
    let old = sb.swap_with_default();
    assert_eq!(old.sections.as_ref().len(), 2);
    assert!(sb.sections.as_ref().is_empty());
}

// ---- an open document: the state dot on its icon and its collaboration switch ----

fn documents() -> Sidebar {
    let section = SidebarSection::create(AzString::from("Open"))
        .with_row(
            SidebarRow::create(AzString::from("book1.xlsx"))
                .with_icon(AzString::from("table_chart"))
                .with_pie(0.7, PieTone::Busy)
                .with_collab(SidebarCollab::Off)
                .with_selected(true)
                .with_tooltip(AzString::from("book1.xlsx, Saving"))
                .with_tag(11),
        )
        .with_row(
            SidebarRow::create(AzString::from("book2.xlsx"))
                .with_icon(AzString::from("table_chart"))
                .with_pie(1.0, PieTone::Good)
                .with_collab(SidebarCollab::On)
                .with_tooltip(AzString::from("book2.xlsx, Saved"))
                .with_tag(12),
        )
        .with_row(SidebarRow::create(AzString::from("notes.xlsx")).with_icon(AzString::from("table_chart")).with_tag(13));
    Sidebar::create().with_section(section).with_form(FormFactor::Desktop)
}

/// The colour a node's `background` declaration gives, as the name the CSS said (`system:success`, ...): the last one.
fn background_of(dom: &Dom) -> Option<azul_css::props::style::StyleBackgroundContent> {
    use azul_css::props::property::CssProperty as P;
    dom.root.style.iter_inline_properties().filter_map(|(p, _)| match p {
        P::BackgroundContent(layers) => layers.get_property().and_then(|l| l.as_ref().last().cloned()),
        _ => None,
    }).last()
}

/// Whether the node answers the pointer entering it (the tooltip).
fn shows_a_tooltip(dom: &Dom) -> bool {
    dom.root
        .get_callbacks()
        .as_ref()
        .iter()
        .any(|cb| cb.event == EventFilter::Hover(HoverEventFilter::MouseEnter))
}

#[test]
fn a_document_row_has_a_state_dot_on_its_icon_and_a_collaboration_icon() {
    let dom = documents().with_state(SidebarState::Expanded).dom();
    assert_eq!(all(&dom, SIDEBAR_ROW_PIE_CLASS).len(), 2, "the two documents that have a state");
    assert_eq!(all(&dom, SIDEBAR_COLLAB_CLASS).len(), 2, "the two that can collaborate");
    let rows = all(&dom, SIDEBAR_ROW_CLASS);
    assert!(first(rows[2], SIDEBAR_ROW_PIE_CLASS).is_none() && first(rows[2], SIDEBAR_COLLAB_CLASS).is_none());
    // The dot is the icon's: one box holding the icon and the dot, ahead of the label, not a mark at the end of the row.
    for dot_box in all(&dom, SIDEBAR_ROW_PIE_CLASS) {
        let parts = dot_box.children.as_ref();
        assert_eq!(parts.len(), 2, "the icon and the dot");
        assert!(matches!(parts[0].root.get_node_type(), azul_core::dom::NodeType::Icon(_)), "the icon first");
    }
}

#[test]
fn the_dot_says_the_state_in_words_and_does_not_choose_its_row() {
    let dom = documents().with_state(SidebarState::Expanded).dom();
    let dot_box = all(&dom, SIDEBAR_ROW_PIE_CLASS)[0];
    assert!(shows_a_tooltip(dot_box), "pointing at the dot shows the state");
    assert!(click_event(dot_box).is_none(), "a press on the dot is a press on its row");
}

#[test]
fn the_dot_is_green_when_settled_yellow_while_waiting_and_red_when_it_needs_the_user() {
    for (tone, ink) in [
        (PieTone::Good, "system:success"),
        (PieTone::Warning, "system:warning"),
        (PieTone::Danger, "system:danger"),
        (PieTone::Busy, "system:accent"),
    ] {
        assert_eq!(super::dot_ink(tone), ink, "{tone:?}");
    }
    // The dot paints with that ink: a background of its own.
    let dom = documents().with_state(SidebarState::Expanded).dom();
    let dot = &all(&dom, SIDEBAR_ROW_PIE_CLASS)[1].children.as_ref()[1];
    assert!(background_of(dot).is_some(), "the dot has a face");
}

#[test]
fn the_dot_has_a_shape_for_each_tone_so_the_state_is_not_colour_alone() {
    let shapes = [
        (PieTone::Good, "check", "#ffffff"),
        (PieTone::Warning, "more_horiz", "#1b1b1b"),
        (PieTone::Danger, "priority_high", "#ffffff"),
        (PieTone::Accent, "", "#ffffff"),
        (PieTone::Busy, "", "#ffffff"),
    ];
    for (tone, glyph, ink) in shapes {
        assert_eq!(super::dot_glyph(tone), glyph, "{tone:?}");
        assert_eq!(super::dot_glyph_ink(tone), ink, "{tone:?}");
    }
    let named: Vec<&str> = shapes.iter().map(|s| s.1).filter(|g| !g.is_empty()).collect();
    assert_eq!(named.len(), 3);
    assert!(named[0] != named[1] && named[1] != named[2] && named[0] != named[2], "three tones, three shapes");
    // a settled document's dot holds its check
    let dom = documents().with_state(SidebarState::Expanded).dom();
    let settled = &all(&dom, SIDEBAR_ROW_PIE_CLASS)[1].children.as_ref()[1];
    let inner = settled.children.as_ref();
    assert_eq!(inner.len(), 1, "the check inside the dot");
    assert!(matches!(inner[0].root.get_node_type(), azul_core::dom::NodeType::Icon(_)));
}

#[test]
fn the_dot_has_the_state_in_words_as_its_name() {
    let dom = documents().with_state(SidebarState::Expanded).dom();
    let boxes = all(&dom, SIDEBAR_ROW_PIE_CLASS);
    let mark = |b: &Dom| b.children.as_ref()[1].root.get_accessibility_info().expect("a name").clone();
    let settled = mark(boxes[1]);
    assert_eq!(settled.role, AccessibilityRole::Graphic);
    assert_eq!(settled.accessibility_name.as_ref().map(|n| n.as_str()), Some("book2.xlsx, Saved"));
    let saving = mark(boxes[0]);
    assert_eq!(saving.accessibility_name.as_ref().map(|n| n.as_str()), Some("book1.xlsx, Saving"));
}

#[test]
fn a_press_and_hold_on_the_dot_says_the_state_and_is_not_the_rows_menu() {
    let dom = documents().with_state(SidebarState::Expanded).dom();
    let dot_box = all(&dom, SIDEBAR_ROW_PIE_CLASS)[0];
    let callbacks = dot_box.root.get_callbacks();
    let kinds: Vec<EventFilter> = callbacks.as_ref().iter().map(|cb| cb.event).collect();
    assert!(kinds.contains(&EventFilter::Hover(HoverEventFilter::MouseEnter)));
    assert!(kinds.contains(&EventFilter::Hover(HoverEventFilter::LongPress)), "a touch screen has no pointer to rest");
    assert!(kinds.contains(&EventFilter::Hover(HoverEventFilter::MouseLeave)));
    // the row's own long press (its menu) is still the row's
    let row = all(&dom, SIDEBAR_ROW_CLASS)[0];
    assert!(row.root.get_callbacks().as_ref().iter().any(|cb| cb.event == EventFilter::Hover(HoverEventFilter::LongPress)));
}

#[test]
fn a_row_on_its_way_shows_a_pie_with_its_fraction_and_a_settled_row_a_dot() {
    let dom = documents().with_state(SidebarState::Expanded).dom();
    let boxes = all(&dom, SIDEBAR_ROW_PIE_CLASS);
    // book1 is at 0.7: the pie; book2 is at 1.0: the dot
    assert!(first(boxes[0], crate::widgets::pie_marker::PIE_MARKER_DISC_CLASS).is_some(), "a pie while it is on its way");
    assert!(first(boxes[1], crate::widgets::pie_marker::PIE_MARKER_DISC_CLASS).is_none(), "a settled row is a dot");
}

#[test]
fn a_row_with_a_state_but_no_icon_still_shows_its_state() {
    let section = SidebarSection::create(AzString::from("Open"))
        .with_row(SidebarRow::create(AzString::from("Draft")).with_pie(1.0, PieTone::Danger).with_tooltip(AzString::from("Draft, Not saved")));
    let dom = Sidebar::create().with_section(section).with_form(FormFactor::Desktop).with_state(SidebarState::Expanded).dom();
    let boxes = all(&dom, SIDEBAR_ROW_PIE_CLASS);
    assert_eq!(boxes.len(), 1, "the mark alone, in the room of an icon");
    assert_eq!(boxes[0].children.as_ref().len(), 1);
    assert!(shows_a_tooltip(boxes[0]));
}

#[test]
fn the_collaboration_icon_asks_for_the_other_state() {
    let dom = documents().with_state(SidebarState::Expanded).dom();
    let icons = all(&dom, SIDEBAR_COLLAB_CLASS);
    let off = click_event(icons[0]).expect("reports");
    assert_eq!((off.kind, off.index, off.tag, off.expand), (SidebarEventKind::RowCollabToggled, 0, 11, true));
    let on = click_event(icons[1]).expect("reports");
    assert_eq!((on.kind, on.index, on.tag, on.expand), (SidebarEventKind::RowCollabToggled, 1, 12, false));
}

#[test]
fn the_collaboration_icon_says_what_it_is_for_a_screen_reader() {
    let dom = documents().with_state(SidebarState::Expanded).dom();
    let icons = all(&dom, SIDEBAR_COLLAB_CLASS);
    assert_eq!(name_of(icons[0]), "azul-sidebar-collaboration-off");
    assert_eq!(name_of(icons[1]), "azul-sidebar-collaboration-on");
    let states = |d: &Dom| d.root.get_accessibility_info().expect("a11y").states.as_ref().to_vec();
    assert!(states(icons[0]).contains(&AccessibilityState::CheckedFalse));
    assert!(states(icons[1]).contains(&AccessibilityState::CheckedTrue));
}

#[test]
fn in_the_rail_a_document_keeps_its_icon_and_its_dot_and_loses_the_collaboration_icon() {
    let dom = documents().with_state(SidebarState::Rail).dom();
    let buttons = all(&dom, SIDEBAR_BUTTON_CLASS);
    assert_eq!(buttons.len(), 3);
    assert!(first(buttons[0], SIDEBAR_ROW_PIE_CLASS).is_some() && first(buttons[1], SIDEBAR_ROW_PIE_CLASS).is_some());
    assert!(first(buttons[2], SIDEBAR_ROW_PIE_CLASS).is_none(), "a document with no state has no dot");
    assert!(all(&dom, SIDEBAR_COLLAB_CLASS).is_empty());
    // The button's own tooltip says the state; the dot adds none of its own.
    assert!(shows_a_tooltip(buttons[0]));
}

#[test]
fn the_shown_row_of_the_rail_is_its_icon_in_the_active_colour_and_has_no_tile_behind_it() {
    let dom = documents().with_state(SidebarState::Rail).dom();
    let buttons = all(&dom, SIDEBAR_BUTTON_CLASS);
    // book1 is selected: the face paints no background of its own at rest (a hover wash is a state, not a fill) ...
    assert!(!rests_on_a_background(buttons[0]), "no tile behind the shown document's icon");
    assert!(!rests_on_a_background(buttons[2]));
    // ... and its glyph is the accent, the others' the quiet ink.
    // ... its face is the accent, the others' the quiet ink; the glyph takes the color of its face.
    let ink_of = |button: &Dom| rests_in_color(button);
    assert_ne!(ink_of(buttons[0]), ink_of(buttons[2]), "the shown icon is coloured, the others are quiet");
}

#[test]
fn a_row_has_no_pie_unless_it_is_given_a_fraction() {
    assert!(!SidebarRow::create(AzString::from("a")).has_pie());
    assert!(SidebarRow::create(AzString::from("a")).with_pie(0.0, PieTone::Accent).has_pie());
    assert!(!SidebarRow::create(AzString::from("a")).with_pie(f32::NAN, PieTone::Accent).has_pie());
    assert!(!SidebarRow::create(AzString::from("a")).with_pie(-0.5, PieTone::Accent).has_pie());
}

#[test]
fn the_tab_row_keeps_clear_of_the_controls_where_the_sidebar_is_narrower_than_they_are() {
    let controls = |state: SidebarState| mail().with_state(state).with_window_controls(78.0, 28.0).header_left_pad();
    assert!((controls(SidebarState::Rail) - 60.0).abs() < 0.001, "the 18 px rail covers 18 of the 78");
    assert!((controls(SidebarState::Expanded) - 0.0).abs() < 0.001);
    assert!((controls(SidebarState::Handle) - 62.0).abs() < 0.001, "the 16 px handle covers 16 of the 78");
    assert!((mail().with_state(SidebarState::Handle).header_left_pad() - 0.0).abs() < 0.001, "no controls at the left");
}

// ---- the column slides: its width is a transition between the states ----

use azul_css::props::{basic::SizeMetric, layout::LayoutWidth, property::CssProperty};

/// The root's declared width as (metric, number), the last one declared.
fn root_width(dom: &Dom) -> Option<(SizeMetric, f32)> {
    dom.root
        .style
        .iter_inline_properties()
        .filter_map(|(p, _)| match p {
            CssProperty::Width(v) => match v.get_property() {
                Some(LayoutWidth::Px(px)) => Some((px.metric, px.number.get())),
                _ => None,
            },
            _ => None,
        })
        .last()
}

fn slides(dom: &Dom) -> bool {
    dom.root
        .style
        .iter_inline_properties()
        .any(|(p, _)| matches!(p, CssProperty::Animation(_)))
}

#[test]
fn a_column_of_a_known_width_slides_between_the_rail_and_the_expanded_sidebar() {
    // the rail is in px; the expanded sidebar of the default width is in rem (it grows with the text size), and an animation
    // between two metrics runs in px; a width the app chose is in px
    for (state, expanded_width, want) in [
        (SidebarState::Rail, 0.0, SizeMetric::Px),
        (SidebarState::Expanded, 0.0, SizeMetric::Rem),
        (SidebarState::Expanded, 300.0, SizeMetric::Px),
    ] {
        let dom = mail().with_state(state).with_expanded_width(expanded_width).dom();
        assert!(slides(&dom), "{state:?}: the width is a transition");
        let (metric, _) = root_width(&dom).expect("a width");
        assert_eq!(metric, want, "{state:?} at {expanded_width}");
    }
}

/// The root's inline declaration of a width property, by `pick`.
fn root_declares(dom: &Dom, pick: impl Fn(&CssProperty) -> bool) -> bool {
    dom.root.style.iter_inline_properties().any(|(p, _)| pick(p))
}

#[test]
fn the_default_expanded_width_is_in_rem_with_a_floor_in_px_and_a_share_of_the_frame_as_its_cap() {
    let dom = mail().with_state(SidebarState::Expanded).dom();
    let (metric, rem) = root_width(&dom).expect("a width");
    assert_eq!((metric, rem), (SizeMetric::Rem, 15.0), "240 px at the default text size");
    assert!(
        root_declares(&dom, |p| matches!(p, CssProperty::MinWidth(v)
            if v.get_property().is_some_and(|w| w.inner.metric == SizeMetric::Px && (w.inner.number.get() - 240.0).abs() < 0.01))),
        "never narrower than 240 px"
    );
    assert!(
        root_declares(&dom, |p| matches!(p, CssProperty::MaxWidth(v)
            if v.get_property().is_some_and(|w| w.inner.metric == SizeMetric::Percent && (w.inner.number.get() - 45.0).abs() < 0.01))),
        "never more than 45 % of the frame: the page keeps its room"
    );
}

#[test]
fn a_width_the_app_chose_stays_in_px_and_a_phones_drawer_is_not_in_rem() {
    let chosen = mail().with_state(SidebarState::Expanded).with_expanded_width(300.0).dom();
    assert_eq!(root_width(&chosen).expect("a width"), (SizeMetric::Px, 300.0));
    assert!(!root_declares(&chosen, |p| matches!(p, CssProperty::MaxWidth(_))), "no cap on a chosen width");
    let drawer = mail().with_form(FormFactor::Phone).with_state(SidebarState::Expanded).dom();
    assert_ne!(root_width(&drawer).expect("a width").0, SizeMetric::Rem);
}

#[test]
fn a_phones_drawer_in_a_frame_of_a_known_width_is_in_px_and_slides() {
    let dom = mail()
        .with_form(FormFactor::Phone)
        .with_state(SidebarState::Expanded)
        .with_frame_width(411.0)
        .dom();
    let (metric, px) = root_width(&dom).expect("a width");
    assert_eq!(metric, SizeMetric::Px);
    assert!((px - 411.0 * 0.76).abs() < 0.01, "76 % of the frame: {px}");
    assert!(slides(&dom));
}

#[test]
fn the_drawers_cap_holds_in_a_wide_frame() {
    let dom = mail()
        .with_form(FormFactor::Phone)
        .with_state(SidebarState::Expanded)
        .with_frame_width(1000.0)
        .dom();
    let (_, px) = root_width(&dom).expect("a width");
    assert!((px - 360.0).abs() < 0.01, "{px}");
}

#[test]
fn a_phones_drawer_in_a_frame_of_no_known_width_is_a_share_and_does_not_slide() {
    let dom = mail()
        .with_form(FormFactor::Phone)
        .with_state(SidebarState::Expanded)
        .dom();
    let (metric, number) = root_width(&dom).expect("a width");
    assert_eq!(metric, SizeMetric::Percent);
    assert!((number - 76.0).abs() < 0.01);
    assert!(!slides(&dom), "no px on one side: the column jumps");
}

#[test]
fn a_frame_width_that_is_no_number_is_no_frame_width() {
    for w in [f32::NAN, f32::INFINITY, -5.0, 0.0] {
        let dom = mail()
            .with_form(FormFactor::Phone)
            .with_state(SidebarState::Expanded)
            .with_frame_width(w)
            .dom();
        assert_eq!(root_width(&dom).expect("a width").0, SizeMetric::Percent, "{w}");
    }
}

// ---- the 18 px rail: navigation at the top, quick access at the bottom ----

use azul_css::props::{layout::LayoutOverflow, layout::LayoutZIndex};

fn root_z(dom: &Dom) -> Option<i32> {
    dom.root
        .style
        .iter_inline_properties()
        .filter_map(|(p, _)| match p {
            CssProperty::ZIndex(v) => match v.get_property() {
                Some(LayoutZIndex::Integer(i)) => Some(*i),
                _ => None,
            },
            _ => None,
        })
        .last()
}

fn root_overflow_x(dom: &Dom) -> Option<LayoutOverflow> {
    dom.root
        .style
        .iter_inline_properties()
        .filter_map(|(p, _)| match p {
            CssProperty::OverflowX(v) => v.get_property().copied(),
            _ => None,
        })
        .last()
}

fn root_overflow_y(dom: &Dom) -> Option<LayoutOverflow> {
    dom.root
        .style
        .iter_inline_properties()
        .filter_map(|(p, _)| match p {
            CssProperty::OverflowY(v) => v.get_property().copied(),
            _ => None,
        })
        .last()
}

fn writer() -> Sidebar {
    mail()
        .with_quick_action(SidebarQuickAction::create(AzString::from("Font colour"), AzString::from("format_color_text")).with_tag(1).with_swatch(ColorU::new_rgb(200, 30, 30)))
        .with_quick_action(
            SidebarQuickAction::create(AzString::from("Bold"), AzString::from("format_bold"))
                .with_tag(2)
                .with_state(SidebarQuickState::Off),
        )
        .with_quick_action(
            SidebarQuickAction::create(AzString::from("Italic"), AzString::from("format_italic"))
                .with_tag(3)
                .with_state(SidebarQuickState::On),
        )
        .with_quick_action(
            SidebarQuickAction::create(AzString::from("Undo"), AzString::from("undo"))
                .with_tag(4)
                .with_state(SidebarQuickState::Disabled),
        )
}

/// [`writer`] with every tool in the rail and in the tools zone.
fn writer_zone() -> Sidebar {
    let mut sidebar = writer();
    let tools: Vec<SidebarQuickAction> = sidebar
        .quick_access
        .clone()
        .into_library_owned_vec()
        .into_iter()
        .map(|t| t.with_place(SidebarToolPlace::Both))
        .collect();
    sidebar.set_quick_access(SidebarQuickActionVec::from_vec(tools));
    sidebar
}

#[test]
fn a_rail_lies_over_the_main_view_beside_it_and_clips_nothing() {
    let rail = mail().with_state(SidebarState::Rail).dom();
    assert_eq!(root_overflow_x(&rail), Some(LayoutOverflow::Visible), "the hit slop reaches out of the 18 px");
    assert_eq!(root_z(&rail), Some(6));
    // an expanded sidebar is a plain column: it clips its rows
    let open = mail().with_state(SidebarState::Expanded).dom();
    assert_eq!(root_overflow_x(&open), Some(LayoutOverflow::Hidden));
    assert_eq!(root_z(&open), None);
}

#[test]
fn every_button_of_the_rail_has_a_slop_that_reaches_inward() {
    let dom = writer().with_help(AzString::from("Help")).with_state(SidebarState::Rail).dom();
    for class in [SIDEBAR_BUTTON_CLASS, SIDEBAR_HELP_CLASS, SIDEBAR_TOGGLE_CLASS] {
        for button in all(&dom, class) {
            assert!(first(button, SIDEBAR_SLOP_CLASS).is_some(), "{class} has its slop");
        }
    }
    // a quick button that cannot run has none: nothing to hit
    let buttons = all(&dom, SIDEBAR_QUICK_BUTTON_CLASS);
    assert_eq!(buttons.len(), 4);
    assert!(first(buttons[0], SIDEBAR_SLOP_CLASS).is_some());
    assert!(first(buttons[3], SIDEBAR_SLOP_CLASS).is_none(), "the disabled one");
}

/// The declared `font-size` of a node in px, the last one declared.
fn font_px(dom: &Dom) -> Option<f32> {
    dom.root
        .style
        .iter_inline_properties()
        .filter_map(|(p, _)| match p {
            CssProperty::FontSize(v) => v.get_property().map(|size| size.inner.number.get()),
            _ => None,
        })
        .last()
}

/// The declared `width` of a node in px, the last one declared.
fn width_px(dom: &Dom) -> Option<f32> {
    root_width(dom).and_then(|(metric, px)| (metric == SizeMetric::Px).then_some(px))
}

/// The words of the bar's slots, first to last.
fn bar_words(dom: &Dom) -> Vec<String> {
    all(dom, SIDEBAR_BAR_WORD_CLASS).into_iter().map(text_of).collect()
}

fn phone_bar(sidebar: Sidebar) -> Dom {
    sidebar.with_form(FormFactor::Phone).with_state(SidebarState::Rail).dom()
}

#[test]
fn a_phones_bar_has_an_icon_and_a_word_in_each_slot_and_no_strip() {
    let dom = phone_bar(writer());
    assert!(has_class(&dom, SIDEBAR_BAR_CLASS) && has_class(&dom, SIDEBAR_RAIL_CLASS));
    // two of the pages (the open one in the second slot) and the two last tools, the most used ones
    let words = bar_words(&dom);
    assert_eq!(words.len(), 5, "{words:?}");
    assert_eq!(words[1..], ["All", "Inbox", "Italic", "Undo"], "the first page, the open one and the tools");
    let kids = dom.children.as_ref();
    assert!(has_class(&kids[0], SIDEBAR_TOGGLE_CLASS), "the drawer's button is the first");
    for slot in kids {
        let least = slot.root.style.iter_inline_properties().any(|(p, _)| {
            matches!(p, CssProperty::MinWidth(v) if v.get_property().is_some_and(|w| w.inner.number.get() >= 44.0))
        });
        assert!(least, "a slot is a finger wide");
    }
    for class in [SIDEBAR_LIST_CLASS, SIDEBAR_QUICK_CLASS, SIDEBAR_FOOT_CLASS, SIDEBAR_SLOP_CLASS] {
        assert!(first(&dom, class).is_none(), "{class} is the strip's");
    }
    // the handle of a desktop is the bar as well
    let handle = writer().with_form(FormFactor::Phone).with_state(SidebarState::Handle).dom();
    assert!(has_class(&handle, SIDEBAR_BAR_CLASS));
}

#[test]
fn the_bars_first_button_asks_for_the_drawer_and_a_page_reports_its_row() {
    let dom = phone_bar(mail());
    let menu = click_event(first(&dom, SIDEBAR_TOGGLE_CLASS).expect("the menu")).expect("it reports");
    assert_eq!((menu.kind, menu.state), (SidebarEventKind::StateChanged, SidebarState::Expanded));
    let pages = all(&dom, SIDEBAR_BUTTON_CLASS);
    let inbox = click_event(pages[2]).expect("a page reports");
    assert_eq!((inbox.kind, inbox.index, inbox.tag), (SidebarEventKind::RowClicked, 2, 3));
    assert_eq!(pages.len(), 4, "without a tool the pages have every slot");
}

#[test]
fn a_status_that_needs_attention_is_a_dot_at_the_menu() {
    let of = |tone| SidebarStatus::badge(AzString::from("Sync"), AzString::from("2"), tone);
    assert!(first(&phone_bar(mail()), SIDEBAR_BAR_DOT_CLASS).is_none());
    assert!(first(&phone_bar(mail().with_status(of(PieTone::Good))), SIDEBAR_BAR_DOT_CLASS).is_none());
    assert!(first(&phone_bar(mail().with_status(of(PieTone::Warning))), SIDEBAR_BAR_DOT_CLASS).is_some());
    let both = [of(PieTone::Warning), of(PieTone::Danger)];
    assert_eq!(status_to_notice(&both).map(|status| status.tone), Some(PieTone::Danger), "the worst one");
}

#[test]
fn a_tool_the_bar_has_no_slot_for_stands_in_the_drawer() {
    let drawer = writer().with_form(FormFactor::Phone).with_state(SidebarState::Expanded).dom();
    let names: Vec<String> = all(&drawer, SIDEBAR_TOOL_BUTTON_CLASS).into_iter().map(name_of).collect();
    assert_eq!(names, ["Font colour", "Bold"], "Italic and Undo are in the bar");
    let desktop = writer().with_form(FormFactor::Desktop).with_state(SidebarState::Expanded).dom();
    assert!(first(&desktop, SIDEBAR_TOOL_BUTTON_CLASS).is_none(), "a desktop's rail holds them all");
}

#[test]
fn a_desktops_rail_keeps_its_18_px_and_13_px_glyphs() {
    let dom = writer().with_form(FormFactor::Desktop).with_state(SidebarState::Rail).dom();
    assert!((width_px(&dom).expect("the rail's width") - 18.0).abs() < 0.001);
    for button in all(&dom, SIDEBAR_QUICK_BUTTON_CLASS) {
        assert!((width_px(button).expect("a face") - 16.0).abs() < 0.001);
        let glyph = button.children.as_ref().first().expect("the glyph");
        assert!((font_px(glyph).expect("a glyph size") - 13.0).abs() < 0.001);
    }
}

#[test]
fn a_slop_is_hit_testable_a_node_with_nothing_of_its_own_would_let_the_press_fall_through() {
    // A node with no callback, cursor or state is not in the hit test: a press on a plain slop landed on the main view under it
    // (found through the real dispatcher). It carries the face's cursor.
    let dom = writer().with_state(SidebarState::Rail).dom();
    let slops = all(&dom, SIDEBAR_SLOP_CLASS);
    assert!(!slops.is_empty());
    for slop in slops {
        assert!(
            slop.root.style.iter_inline_properties().any(|(p, _)| matches!(p, CssProperty::Cursor(_))),
            "the slop has a cursor"
        );
    }
}

#[test]
fn the_rail_groups_are_as_wide_as_the_face_and_its_slop_and_the_rail_itself_is_18() {
    let dom = writer().with_state(SidebarState::Rail).dom();
    let (metric, px) = root_width(&dom).expect("a width");
    assert_eq!(metric, SizeMetric::Px);
    assert!((px - 18.0).abs() < 0.001);
    for class in [SIDEBAR_LIST_CLASS, SIDEBAR_QUICK_CLASS, SIDEBAR_FOOT_CLASS] {
        let group = first(&dom, class).expect("a group");
        let (metric, w) = root_width(group).expect("a width");
        assert_eq!(metric, SizeMetric::Px);
        assert!((w - 36.0).abs() < 0.001, "{class}: face and slop: {w}");
    }
}

#[test]
fn the_quick_access_buttons_are_between_the_navigation_and_the_foot_in_the_app_s_order() {
    let dom = writer().with_help(AzString::from("Help")).with_state(SidebarState::Rail).dom();
    // the root's children: the navigation list, the quick group, the foot, the spacer
    let kids: Vec<&Dom> = dom.children.as_ref().iter().collect();
    let order: Vec<&str> = kids
        .iter()
        .map(|k| {
            if has_class(k, SIDEBAR_LIST_CLASS) {
                "nav"
            } else if has_class(k, SIDEBAR_QUICK_CLASS) {
                "quick"
            } else if has_class(k, SIDEBAR_FOOT_CLASS) {
                "foot"
            } else if has_class(k, SIDEBAR_RULE_CLASS) {
                "rule"
            } else {
                "other"
            }
        })
        .collect();
    // the node after the foot is the spacer that takes the free height under the expand button
    assert_eq!(order, vec!["nav", "quick", "foot", "other"]);
    // the buttons keep the order the app gave: the last is the nearest to the thumb
    let names: Vec<String> = all(&dom, SIDEBAR_QUICK_BUTTON_CLASS).into_iter().map(name_of).collect();
    assert_eq!(names, vec!["Font colour", "Bold", "Italic", "Undo"]);
}

#[test]
fn a_rail_without_quick_access_has_no_quick_group_and_no_extra_hairline() {
    let dom = mail().with_state(SidebarState::Rail).dom();
    assert!(first(&dom, SIDEBAR_QUICK_CLASS).is_none());
    assert_eq!(all(&dom, SIDEBAR_RULE_CLASS).len(), 0);
}

#[test]
fn an_expanded_sidebar_leaves_out_the_tools_that_are_for_the_rail_only() {
    let dom = writer().with_state(SidebarState::Expanded).dom();
    assert!(first(&dom, SIDEBAR_TOOLS_CLASS).is_none(), "the default place is the rail");
    assert!(all(&dom, SIDEBAR_TOOL_BUTTON_CLASS).is_empty());
    assert_eq!(all(&dom, SIDEBAR_RULE_CLASS).len(), 1, "the one over the foot");
}

#[test]
fn an_expanded_sidebar_shows_the_tools_as_a_grid_under_the_list_and_not_as_the_rails_group() {
    let dom = writer_zone().with_state(SidebarState::Expanded).dom();
    assert!(all(&dom, SIDEBAR_QUICK_BUTTON_CLASS).is_empty(), "the rail's buttons are the rail's");
    assert!(first(&dom, SIDEBAR_QUICK_CLASS).is_none());
    let names: Vec<String> = all(&dom, SIDEBAR_TOOL_BUTTON_CLASS).into_iter().map(name_of).collect();
    assert_eq!(names, vec!["Font colour", "Bold", "Italic", "Undo"], "the app's order");
    // the zone stands between the list and the foot
    let order: Vec<&str> = dom
        .children
        .as_ref()
        .iter()
        .filter_map(|k| {
            if has_class(k, SIDEBAR_LIST_CLASS) {
                Some("list")
            } else if has_class(k, SIDEBAR_TOOLS_CLASS) {
                Some("tools")
            } else if has_class(k, SIDEBAR_FOOT_CLASS) {
                Some("foot")
            } else {
                None
            }
        })
        .collect();
    assert_eq!(order, vec!["list", "tools", "foot"]);
}

#[test]
fn a_sidebar_without_tools_has_no_zone_and_no_extra_hairline() {
    let dom = mail().with_state(SidebarState::Expanded).dom();
    assert!(first(&dom, SIDEBAR_TOOLS_CLASS).is_none());
    assert_eq!(all(&dom, SIDEBAR_RULE_CLASS).len(), 1, "the one over the foot");
    let rail = writer().with_state(SidebarState::Rail).dom();
    assert!(first(&rail, SIDEBAR_TOOLS_CLASS).is_none(), "the rail has no zone");
}

#[test]
fn a_tool_button_is_28_px_with_a_pointer_and_44_pt_under_a_finger() {
    let desktop = writer_zone().with_form(FormFactor::Desktop).with_state(SidebarState::Expanded).dom();
    let phone = writer_zone().with_form(FormFactor::Phone).with_state(SidebarState::Expanded).dom();
    for (dom, side, glyph) in [(&desktop, 28.0, 16.0), (&phone, 44.0, 24.0)] {
        for button in all(dom, SIDEBAR_TOOL_BUTTON_CLASS) {
            assert!((width_px(button).expect("a width") - side).abs() < 0.001);
            let icon = &button.children.as_ref()[0];
            assert!((font_px(icon).expect("a glyph size") - glyph).abs() < 0.001);
        }
    }
}

#[test]
fn tools_of_one_group_stand_together_under_the_groups_title() {
    let tool = |name: &str, group: &str| {
        SidebarQuickAction::create(AzString::from(name), AzString::from("star"))
            .with_group(AzString::from(group))
            .with_place(SidebarToolPlace::Zone)
    };
    let dom = mail()
        .with_quick_action(tool("Bold", "Character"))
        .with_quick_action(tool("Italic", "Character"))
        .with_quick_action(tool("Left", "Paragraph"))
        .with_quick_action(tool("Undo", ""))
        .with_state(SidebarState::Expanded)
        .dom();
    let zone = first(&dom, SIDEBAR_TOOLS_CLASS).expect("the zone");
    let titles: Vec<String> = all(zone, SIDEBAR_TOOLS_TITLE_CLASS).into_iter().map(|t| text_of(t).trim().to_string()).collect();
    assert_eq!(titles, vec!["Character", "Paragraph"], "a group without a name has no title");
    // a title and a row of buttons for each of the two named groups, a row for the last
    assert_eq!(zone.children.as_ref().len(), 5);
    let rows: Vec<usize> = zone
        .children
        .as_ref()
        .iter()
        .filter(|c| !has_class(c, SIDEBAR_TOOLS_TITLE_CLASS))
        .map(|c| c.children.as_ref().len())
        .collect();
    assert_eq!(rows, vec![2, 1, 1]);
}

/// Three groups: "Character" (two tools), "Paragraph" (three) and an untitled one (one).
fn grouped() -> Sidebar {
    let tool = |name: &str, tag: usize, group: &str| {
        SidebarQuickAction::create(AzString::from(name), AzString::from("star"))
            .with_tag(tag)
            .with_group(AzString::from(group))
            .with_place(SidebarToolPlace::Zone)
    };
    mail()
        .with_quick_action(tool("Bold", 10, "Character"))
        .with_quick_action(tool("Italic", 11, "Character"))
        .with_quick_action(tool("Left", 20, "Paragraph"))
        .with_quick_action(tool("Centre", 21, "Paragraph"))
        .with_quick_action(tool("Right", 22, "Paragraph"))
        .with_quick_action(tool("Undo", 30, ""))
}

fn tool_names(dom: &Dom) -> Vec<String> {
    all(dom, SIDEBAR_TOOL_BUTTON_CLASS).into_iter().map(name_of).collect()
}

#[test]
fn every_group_of_tools_starts_open() {
    let dom = grouped().with_state(SidebarState::Expanded).dom();
    assert_eq!(tool_names(&dom), vec!["Bold", "Italic", "Left", "Centre", "Right", "Undo"]);
    let titles = all(&dom, SIDEBAR_TOOLS_TITLE_CLASS);
    for title in titles {
        let states = title.root.get_accessibility_info().expect("a11y").states.as_ref().to_vec();
        assert_eq!(states, vec![AccessibilityState::Expanded], "{}", name_of(title));
    }
}

#[test]
fn a_folded_group_keeps_its_title_and_loses_its_tools() {
    // bit 1 is the second group: Paragraph
    let dom = grouped().with_closed_groups(0b10).with_state(SidebarState::Expanded).dom();
    assert_eq!(tool_names(&dom), vec!["Bold", "Italic", "Undo"]);
    let titles = all(&dom, SIDEBAR_TOOLS_TITLE_CLASS);
    assert_eq!(titles.len(), 2, "both titles stay");
    let states = |d: &Dom| d.root.get_accessibility_info().expect("a11y").states.as_ref().to_vec();
    assert_eq!(states(titles[0]), vec![AccessibilityState::Expanded]);
    assert_eq!(states(titles[1]), vec![AccessibilityState::Collapsed]);
    assert_eq!(name_of(titles[1]), "Paragraph");
}

#[test]
fn a_group_without_a_title_never_folds() {
    // bit 2 is the untitled group
    let dom = grouped().with_closed_groups(0b100).with_state(SidebarState::Expanded).dom();
    assert!(tool_names(&dom).contains(&"Undo".to_string()));
}

#[test]
fn the_title_of_a_group_reports_the_groups_place_its_first_tag_and_the_state_asked_for() {
    let open = grouped().with_state(SidebarState::Expanded).dom();
    let titles = all(&open, SIDEBAR_TOOLS_TITLE_CLASS);
    let first = click_event(titles[0]).expect("a title reports");
    assert_eq!((first.kind, first.index, first.tag, first.expand), (SidebarEventKind::ToolGroupToggled, 0, 10, false), "an open group asks to close");
    let second = click_event(titles[1]).expect("a title reports");
    assert_eq!((second.index, second.tag), (1, 20));
    let folded = grouped().with_closed_groups(0b10).with_state(SidebarState::Expanded).dom();
    let titles = all(&folded, SIDEBAR_TOOLS_TITLE_CLASS);
    let again = click_event(titles[1]).expect("a title reports");
    assert_eq!((again.index, again.expand), (1, true), "a folded group asks to open");
}

#[test]
fn a_groups_title_is_as_tall_as_a_row_folded_or_not() {
    fn min_height(dom: &Dom) -> Option<f32> {
        dom.root
            .style
            .iter_inline_properties()
            .filter_map(|(p, _)| match p {
                CssProperty::MinHeight(v) => v.get_property().map(|h| h.inner.number.get()),
                _ => None,
            })
            .last()
    }
    for (form, row) in [(FormFactor::Phone, 44.0), (FormFactor::Desktop, 28.0)] {
        for closed in [0_u64, 0b11] {
            let dom = grouped().with_closed_groups(closed).with_form(form).with_state(SidebarState::Expanded).dom();
            for title in all(&dom, SIDEBAR_TOOLS_TITLE_CLASS) {
                assert_eq!(min_height(title), Some(row), "{form:?}, closed {closed:b}");
            }
        }
    }
}

#[test]
fn a_group_past_the_sixty_fourth_is_never_folded() {
    assert!(group_closed(u64::MAX, 0));
    assert!(group_closed(u64::MAX, 63));
    assert!(!group_closed(u64::MAX, 64));
    assert!(!group_closed(0, 5));
    assert!(group_closed(0b100, 2) && !group_closed(0b100, 1));
}

#[test]
fn the_tools_zone_takes_at_most_half_of_the_column_and_scrolls_inside() {
    let dom = writer_zone().with_state(SidebarState::Expanded).dom();
    let zone = first(&dom, SIDEBAR_TOOLS_CLASS).expect("the zone");
    let max_h = zone.root.style.iter_inline_properties().find_map(|(p, _)| match p {
        CssProperty::MaxHeight(v) => v.get_property().map(|h| (h.inner.metric, h.inner.number.get())),
        _ => None,
    });
    assert_eq!(max_h, Some((SizeMetric::Percent, 50.0)));
    assert_eq!(root_overflow_y(zone), Some(LayoutOverflow::Auto));
}

#[test]
fn a_tool_shows_where_its_place_says_and_reports_its_place_in_the_apps_list() {
    let tool = |name: &str, tag: usize, place: SidebarToolPlace| {
        SidebarQuickAction::create(AzString::from(name), AzString::from("star")).with_tag(tag).with_place(place)
    };
    let sidebar = Sidebar::create()
        .with_form(FormFactor::Desktop)
        .with_quick_action(tool("A", 1, SidebarToolPlace::Rail))
        .with_quick_action(tool("B", 2, SidebarToolPlace::Zone))
        .with_quick_action(tool("C", 3, SidebarToolPlace::Both));
    let rail = sidebar.clone().with_state(SidebarState::Rail).dom();
    let in_rail: Vec<String> = all(&rail, SIDEBAR_QUICK_BUTTON_CLASS).into_iter().map(name_of).collect();
    assert_eq!(in_rail, vec!["A", "C"]);
    let expanded = sidebar.with_state(SidebarState::Expanded).dom();
    let tools = all(&expanded, SIDEBAR_TOOL_BUTTON_CLASS);
    let in_zone: Vec<String> = tools.iter().copied().map(name_of).collect();
    assert_eq!(in_zone, vec!["B", "C"]);
    // the index is the place in the list the app gave, in the zone and in the rail
    let event = click_event(tools[1]).expect("the tool reports");
    assert_eq!((event.kind, event.index, event.tag), (SidebarEventKind::QuickAction, 2, 3));
    let rail_event = click_event(all(&rail, SIDEBAR_QUICK_BUTTON_CLASS)[1]).expect("the rail's tool reports");
    assert_eq!((rail_event.index, rail_event.tag), (2, 3));
}

#[test]
fn a_tool_button_says_its_state_to_a_screen_reader_in_the_zone_too() {
    let dom = writer_zone().with_state(SidebarState::Expanded).dom();
    let buttons = all(&dom, SIDEBAR_TOOL_BUTTON_CLASS);
    let states = |d: &Dom| d.root.get_accessibility_info().expect("a11y").states.as_ref().to_vec();
    assert!(states(buttons[1]).contains(&AccessibilityState::CheckedFalse));
    assert!(states(buttons[2]).contains(&AccessibilityState::CheckedTrue));
    assert!(states(buttons[3]).contains(&AccessibilityState::Unavailable));
    assert!(click_event(buttons[3]).is_none(), "a disabled tool reports nothing");
    let zone = first(&dom, SIDEBAR_TOOLS_CLASS).expect("the zone");
    assert_eq!(name_of(zone), "azul-sidebar-tools", "a word of the engine: \"Tools\"");
}

#[test]
fn a_quick_button_reports_its_place_its_tag_and_the_state_a_toggle_is_asked_for() {
    let dom = writer().with_state(SidebarState::Rail).dom();
    let buttons = all(&dom, SIDEBAR_QUICK_BUTTON_CLASS);
    let plain = click_event(buttons[0]).expect("a plain button reports");
    assert_eq!((plain.kind, plain.index, plain.tag, plain.expand), (SidebarEventKind::QuickAction, 0, 1, false));
    let off = click_event(buttons[1]).expect("a toggle that is off reports");
    assert_eq!((off.kind, off.index, off.tag, off.expand), (SidebarEventKind::QuickAction, 1, 2, true), "off asks for on");
    let on = click_event(buttons[2]).expect("a toggle that is on reports");
    assert_eq!((on.index, on.tag, on.expand), (2, 3, false), "on asks for off");
    assert!(click_event(buttons[3]).is_none(), "a disabled button reports nothing");
}

#[test]
fn a_quick_button_says_its_state_to_a_screen_reader() {
    let dom = writer().with_state(SidebarState::Rail).dom();
    let buttons = all(&dom, SIDEBAR_QUICK_BUTTON_CLASS);
    let states = |d: &Dom| d.root.get_accessibility_info().expect("a11y").states.as_ref().to_vec();
    assert!(states(buttons[0]).is_empty());
    assert!(states(buttons[1]).contains(&AccessibilityState::CheckedFalse));
    assert!(states(buttons[2]).contains(&AccessibilityState::CheckedTrue));
    assert!(states(buttons[3]).contains(&AccessibilityState::Unavailable));
    assert_eq!(buttons[3].root.get_tab_index(), Some(TabIndex::NoKeyboardFocus), "no stop on what cannot run");
    // a toggle that is on is marked selected, and its icon is the active colour (no tile behind it)
    assert!(has_class(buttons[2], SIDEBAR_SELECTED_CLASS) && !has_class(buttons[1], SIDEBAR_SELECTED_CLASS));
}

#[test]
fn a_swatch_is_a_colour_bar_under_the_icon() {
    let dom = writer().with_state(SidebarState::Rail).dom();
    let buttons = all(&dom, SIDEBAR_QUICK_BUTTON_CLASS);
    // the colour button has one more child than the plain bold: the bar (and the slop in both)
    assert_eq!(buttons[0].children.as_ref().len(), buttons[1].children.as_ref().len() + 1);
}

#[test]
fn more_pinned_tools_than_the_rail_has_room_for_leave_the_rail_and_the_first_are_kept() {
    let many: Vec<SidebarQuickAction> = (0..MAX_QUICK_ACTIONS + 4)
        .map(|i| SidebarQuickAction::create(AzString::from(format!("a{i}")), AzString::from("star")).with_tag(i))
        .collect();
    let kept = rail_tools(&many);
    assert_eq!(kept.len(), MAX_QUICK_ACTIONS);
    assert_eq!((kept[0].0, kept[0].1.tag), (0, 0));
    assert_eq!(kept[MAX_QUICK_ACTIONS - 1].1.tag, MAX_QUICK_ACTIONS - 1);
}

#[test]
fn more_tools_than_the_zone_holds_are_dropped_and_the_first_are_kept() {
    let many: Vec<SidebarQuickAction> = (0..MAX_TOOLS + 3)
        .map(|i| SidebarQuickAction::create(AzString::from(format!("a{i}")), AzString::from("star")).with_tag(i))
        .collect();
    let kept = limited_tools(many);
    assert_eq!(kept.len(), MAX_TOOLS);
    assert_eq!(kept[MAX_TOOLS - 1].tag, MAX_TOOLS - 1);
}

#[test]
fn a_rail_with_an_app_callback_listens_for_the_swipe_and_one_without_does_not() {
    extern "C" fn nothing(_: RefAny, _: CallbackInfo, _: SidebarEvent) -> Update {
        Update::DoNothing
    }
    let with = mail().with_on_event(RefAny::new(()), nothing as SidebarOnEventCallbackType).with_state(SidebarState::Rail).dom();
    let events: Vec<EventFilter> = with.root.get_callbacks().as_ref().iter().map(|c| c.event).collect();
    // the press lands on the rail; the moves and the end are window-level (the pointer is over the main view by then, and a finger is
    // delivered to the node under it only)
    for filter in [
        EventFilter::Hover(HoverEventFilter::MouseDown),
        EventFilter::Hover(HoverEventFilter::TouchStart),
        EventFilter::Window(WindowEventFilter::MouseMove),
        EventFilter::Window(WindowEventFilter::TouchMove),
        EventFilter::Window(WindowEventFilter::MouseUp),
        EventFilter::Window(WindowEventFilter::TouchEnd),
        EventFilter::Window(WindowEventFilter::TouchCancel),
    ] {
        assert!(events.contains(&filter), "{filter:?}");
    }
    let without = mail().with_state(SidebarState::Rail).dom();
    assert!(without.root.get_callbacks().as_ref().is_empty());
    // an expanded sidebar has no swipe
    let open = mail().with_on_event(RefAny::new(()), nothing as SidebarOnEventCallbackType).with_state(SidebarState::Expanded).dom();
    assert!(open.root.get_callbacks().as_ref().is_empty());
}

// ---- the status slot: a pie or a badge, the app's data ----

#[test]
fn a_badge_is_a_status_too_with_its_text_in_the_pill() {
    let badge = SidebarStatus::badge(AzString::from("Unread"), AzString::from("12"), PieTone::Danger);
    assert_eq!(badge.shape, SidebarStatusShape::Badge);
    for state in [SidebarState::Rail, SidebarState::Expanded] {
        let dom = Sidebar::create().with_status(badge.clone()).with_state(state).with_form(FormFactor::Desktop).dom();
        let status = first(&dom, SIDEBAR_STATUS_CLASS).expect("a status");
        assert!(first(status, SIDEBAR_STATUS_BADGE_CLASS).is_some(), "{state:?}");
        assert_eq!(name_of(status), "Unread, 12");
        assert!(first(status, crate::widgets::pie_marker::PIE_MARKER_DISC_CLASS).is_none(), "no pie in a badge");
    }
    let dom = Sidebar::create().with_status(badge).with_state(SidebarState::Rail).dom();
    assert!(text_of(first(&dom, SIDEBAR_STATUS_BADGE_CLASS).expect("the pill")).contains("12"));
}

#[test]
fn a_badge_without_text_is_a_dot_and_a_long_text_is_cut_to_three_characters() {
    let dot = badge_dom("", PieTone::Warning, 13.0);
    assert!(text_of(&dot).is_empty());
    let long = badge_dom("12345", PieTone::Accent, 13.0);
    assert_eq!(text_of(&long), "123");
}

#[test]
fn the_expanded_badge_row_does_not_say_its_text_twice() {
    let badge = SidebarStatus::badge(AzString::from("Unread"), AzString::from("12"), PieTone::Accent);
    let dom = Sidebar::create().with_status(badge).with_state(SidebarState::Expanded).with_form(FormFactor::Desktop).dom();
    let said = text_of(first(&dom, SIDEBAR_STATUS_CLASS).expect("a status row"));
    assert_eq!(said.matches("12").count(), 1, "{said}");
}

#[test]
fn the_slot_holds_what_the_app_gives_it_and_nothing_of_its_own() {
    // a sidebar nobody gave a status has none: the sync and the drive-full pies are only examples
    let dom = mail().with_state(SidebarState::Rail).dom();
    assert!(all(&dom, SIDEBAR_STATUS_CLASS).is_empty());
    assert!(SidebarStatusVec::from_const_slice(&[]).as_ref().is_empty());
    assert!(Sidebar::create().statuses.as_ref().is_empty() && Sidebar::create().quick_access.as_ref().is_empty());
}

#[test]
fn a_phone_has_no_window_controls_whatever_it_is_told() {
    // a camera housing's safe area looks like controls at the left to a strip that asks the system
    let phone = mail().with_form(FormFactor::Phone).with_state(SidebarState::Rail).with_window_controls(44.0, 28.0);
    assert!(first(&phone.clone().dom(), SIDEBAR_CONTROLS_CLASS).is_none(), "no band on a phone");
    assert!(phone.header_left_pad().abs() < 0.001);
    let desktop = mail().with_form(FormFactor::Desktop).with_state(SidebarState::Rail).with_window_controls(44.0, 28.0);
    assert!(first(&desktop.clone().dom(), SIDEBAR_CONTROLS_CLASS).is_some());
    assert!((desktop.header_left_pad() - 26.0).abs() < 0.001);
}

// ---- the DOM id of the root ----

fn root_has_id(dom: &Dom, id: &str) -> bool {
    dom.root.get_ids_and_classes().as_ref().iter().any(|c| c.as_id() == Some(id))
}

#[test]
fn the_root_has_the_dom_id_the_app_gave_in_every_state_and_none_otherwise() {
    for state in [SidebarState::Expanded, SidebarState::Rail, SidebarState::Handle] {
        let named = mail().with_state(state).with_dom_id(AzString::from("mail-sidebar")).dom();
        assert!(root_has_id(&named, "mail-sidebar"), "{state:?}");
        assert!(has_class(&named, SIDEBAR_CLASS), "the id is added to the classes, not instead of them");
        let plain = mail().with_state(state).dom();
        assert!(!plain.root.get_ids_and_classes().as_ref().iter().any(|c| c.as_id().is_some()), "{state:?}");
    }
}

// ---- the text size of the user: the rail is chrome, the rows follow the text ----

use crate::widgets::sidebar_layout::{declares, declares_chrome_cap};
use azul_css::props::property::CssPropertyType;

#[test]
fn the_rail_caps_the_text_size_of_its_glyphs_and_the_expanded_sidebar_follows_the_text() {
    let rail = mail().with_state(SidebarState::Rail).dom();
    assert!(declares_chrome_cap(&rail.root.style), "the rail is chrome: its glyphs keep to the 18 px column");
    let expanded = mail().with_state(SidebarState::Expanded).dom();
    assert!(!declares_chrome_cap(&expanded.root.style), "the expanded rows grow with the user's text");
}

#[test]
fn a_row_and_a_section_title_are_as_tall_as_their_text_needs_above_a_floor() {
    let dom = mail().with_state(SidebarState::Expanded).dom();
    for class in [SIDEBAR_ROW_CLASS, SIDEBAR_SECTION_CLASS] {
        let nodes = all(&dom, class);
        assert!(!nodes.is_empty(), "{class}: there are some");
        for node in nodes {
            assert!(declares(&node.root.style, CssPropertyType::MinHeight), "{class}: a floor");
            assert!(!declares(&node.root.style, CssPropertyType::Height), "{class}: not a fixed height");
        }
    }
}

#[test]
fn the_outline_lists_carry_the_name_of_the_sidebar() {
    for state in [SidebarState::Rail, SidebarState::Expanded] {
        let dom = mail().with_label(AzString::from("Mail folders")).with_state(state).dom();
        let list = first(&dom, SIDEBAR_LIST_CLASS).expect("the list");
        assert_eq!(name_of(list), "Mail folders", "{state:?}: a list a screen reader reads has a name");
    }
}

// ---- an expanded status row is as wide as the column ----

fn display_of(dom: &Dom) -> Option<azul_css::props::layout::LayoutDisplay> {
    dom.root
        .style
        .iter_inline_properties()
        .filter_map(|(p, _)| match p {
            CssProperty::Display(v) => v.get_property().copied(),
            _ => None,
        })
        .last()
}

fn flex_shrink_of(dom: &Dom) -> Option<f32> {
    dom.root
        .style
        .iter_inline_properties()
        .filter_map(|(p, _)| match p {
            CssProperty::FlexShrink(v) => v.get_property().map(|s| s.inner.get()),
            _ => None,
        })
        .last()
}

#[test]
fn the_rails_quick_strip_gives_way_before_the_foot_does() {
    let dom = writer().with_state(SidebarState::Rail).dom();
    let quick = first(&dom, SIDEBAR_QUICK_CLASS).expect("the strip");
    let list = first(&dom, SIDEBAR_LIST_CLASS).expect("the navigation");
    let (strip, navigation) = (flex_shrink_of(quick).expect("shrinks"), flex_shrink_of(list).expect("shrinks"));
    assert!(strip > 1000.0 * navigation && navigation > 0.0, "the strip shrinks first, then the navigation: {strip}, {navigation}");
    assert_eq!(root_overflow_y(quick), Some(LayoutOverflow::Auto), "and scrolls inside itself");
    let foot = first(&dom, SIDEBAR_FOOT_CLASS).expect("the foot");
    assert_eq!(flex_shrink_of(foot), Some(0.0), "the toggle stays in the window");
}

/// The room the navigation of `sidebar`'s rail keeps in a window too short for it.
fn kept_navigation(sidebar: Sidebar) -> f32 {
    let dom = sidebar.with_state(SidebarState::Rail).dom();
    let list = first(&dom, SIDEBAR_LIST_CLASS).expect("the navigation");
    list.root
        .style
        .iter_inline_properties()
        .filter_map(|(property, _)| match property {
            CssProperty::MinHeight(v) => v.get_property().map(|h| h.inner.to_pixels_internal(0.0, 16.0, 16.0)),
            _ => None,
        })
        .last()
        .expect("a least height")
}

/// It was two buttons' height whatever was in it: a hole at the top of a rail that has only tools (a calendar's).
#[test]
fn a_rail_without_navigation_keeps_no_room_for_it() {
    let status = || SidebarStatus::badge(AzString::from("Unread"), AzString::from("3"), PieTone::Accent);
    assert!(kept_navigation(mail()) > 0.0, "buttons keep their room");
    assert_eq!(kept_navigation(Sidebar::create().with_status(status())), 0.0, "nothing keeps none");
}

#[test]
fn an_expanded_status_row_sits_in_blocks_as_wide_as_the_column_and_a_rail_keeps_the_dialogs_own_shape() {
    use azul_css::props::layout::LayoutDisplay;
    let status = SidebarStatus::badge(AzString::from("Unread"), AzString::from("3"), PieTone::Accent);
    let expanded = Sidebar::create()
        .with_status(status.clone())
        .with_state(SidebarState::Expanded)
        .with_form(FormFactor::Desktop)
        .dom();
    // the dialog's own classes: its wrapper and its invoker are inline blocks, which shrink to fit
    let wrapper = first(&expanded, "__azul-native-dialog").expect("the popover's wrapper");
    assert_eq!(display_of(wrapper), Some(LayoutDisplay::Block), "a shrink-to-fit wrapper cannot give the row the column's width");
    let invoker = first(wrapper, "__azul-native-dialog-invoker").expect("its invoker");
    assert_eq!(display_of(invoker), Some(LayoutDisplay::Block));
    let rail = Sidebar::create().with_status(status).with_state(SidebarState::Rail).with_form(FormFactor::Desktop).dom();
    let wrapper = first(&rail, "__azul-native-dialog").expect("the popover's wrapper");
    assert_eq!(display_of(wrapper), Some(LayoutDisplay::InlineBlock), "the rail keeps the dialog's own shape");
}

#[test]
fn the_label_of_an_expanded_status_row_keeps_its_width_and_the_text_gives_way() {
    let status = SidebarStatus::create(AzString::from("Sync"), 0.5, PieTone::Busy)
        .with_text(AzString::from("All folders are up to date. Connected to localhost"));
    let dom = Sidebar::create().with_status(status).with_state(SidebarState::Expanded).with_form(FormFactor::Desktop).dom();
    let row = first(&dom, SIDEBAR_STATUS_CLASS).expect("the status row");
    let kids = row.children.as_ref();
    assert_eq!(kids.len(), 3, "the mark, the label, the text");
    assert_eq!(text_of(&kids[1]), "Sync");
    assert_eq!(flex_shrink_of(&kids[1]), Some(0.0), "the label has its natural width first");
    assert_eq!(flex_shrink_of(&kids[2]), Some(1.0), "the text takes what is left");
}

#[test]
fn the_handles_grab_bar_paints_a_background_in_every_surface() {
    for surface in [SidebarSurface::Theme, SidebarSurface::Inherit, SidebarSurface::Leather, SidebarSurface::BlueJeans, SidebarSurface::Aluminium, SidebarSurface::Vellum] {
        let dom = mail().with_state(SidebarState::Handle).with_surface(surface).dom();
        let grab = first(&dom, SIDEBAR_GRAB_CLASS).expect("the handle has its grab bar");
        assert!(paints_a_background(grab), "{surface:?}: the grab bar's background parsed (it is the surface's ink)");
    }
}

fn flex_grow_of(dom: &Dom) -> Option<f32> {
    dom.root
        .style
        .iter_inline_properties()
        .filter_map(|(p, _)| match p {
            CssProperty::FlexGrow(v) => v.get_property().map(|g| g.inner.get()),
            _ => None,
        })
        .last()
}

#[test]
fn the_expand_button_of_the_rail_stands_under_the_tools_not_at_the_window_foot() {
    let dom = writer().with_form(FormFactor::Desktop).with_state(SidebarState::Rail).dom();
    let list = first(&dom, SIDEBAR_LIST_CLASS).expect("the navigation list");
    assert_ne!(flex_grow_of(list), Some(1.0), "the list does not push the foot down");
    let kids: Vec<&Dom> = dom.children.as_ref().iter().collect();
    let foot = kids.iter().position(|k| has_class(k, SIDEBAR_FOOT_CLASS)).expect("the foot");
    assert_eq!(
        flex_grow_of(kids[foot + 1]),
        Some(1.0),
        "the free height is under the foot: {:?}",
        kids[foot + 1].root.style
    );
}

/// The node that holds the text `label` as its own child.
fn label_node<'a>(dom: &'a Dom, label: &str) -> Option<&'a Dom> {
    let holds = dom.children.as_ref().iter().any(|c| {
        matches!(c.root.get_node_type(), azul_core::dom::NodeType::Text(t) if t.as_ref().as_str() == label)
    });
    if holds {
        return Some(dom);
    }
    dom.children.as_ref().iter().find_map(|c| label_node(c, label))
}

fn declares_ink(dom: &Dom) -> bool {
    use azul_css::props::property::CssPropertyType;
    dom.root.style.iter_inline_properties().any(|(property, _)| property.get_type() == CssPropertyType::TextColor)
}

#[test]
fn a_quiet_row_says_its_label_in_the_ink_of_the_icons_and_a_plain_row_in_the_sidebars() {
    let lists = SidebarSection::create(AzString::from("Lists"))
        .with_row(SidebarRow::create(AzString::from("Groceries")).with_icon(AzString::from("list")).with_tag(1))
        .with_row(
            SidebarRow::create(AzString::from("New list"))
                .with_icon(AzString::from("playlist_add"))
                .with_quiet(true)
                .with_tag(2),
        );
    let dom = Sidebar::create().with_section(lists).with_form(FormFactor::Desktop).with_state(SidebarState::Expanded).dom();
    assert!(declares_ink(label_node(&dom, "New list").expect("the command row's label")));
    assert!(!declares_ink(label_node(&dom, "Groceries").expect("the list's label")), "a destination keeps the sidebar's ink");
    assert!(!SidebarRow::create(AzString::from("x")).quiet, "a row is plain by default");
}
