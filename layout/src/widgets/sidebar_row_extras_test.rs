//! A row's state glyph, the right click that asks for the row's menu, and the drops a row takes
//! (what a file manager's source list needs of the widget).

use azul_core::dom::TabIndex;

use super::*;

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

/// The event a node reports for `filter` (its callback's carrier, read without a window).
fn event_on(dom: &Dom, filter: EventFilter) -> Option<SidebarEvent> {
    dom.root
        .get_callbacks()
        .as_ref()
        .iter()
        .filter(|cb| cb.event == filter)
        .find_map(|cb| {
            let mut data = cb.refany.clone();
            data.downcast_ref::<PartRef>().map(|p| p.event)
        })
}

fn has_callback(dom: &Dom, filter: EventFilter) -> bool {
    dom.root.get_callbacks().as_ref().iter().any(|cb| cb.event == filter)
}

fn drive() -> Sidebar {
    let section = SidebarSection::create(AzString::from("Cloud"))
        .with_row(
            SidebarRow::create(AzString::from("Backups"))
                .with_icon(AzString::from("cloud"))
                .with_status(AzString::from("cloud_done"), AzString::from("Connected"))
                .with_accepts_drops(true)
                .with_tag(7),
        )
        .with_row(SidebarRow::create(AzString::from("Add drive")).with_icon(AzString::from("add_link")).with_tag(8));
    Sidebar::create().with_section(section).with_form(FormFactor::Desktop)
}

#[test]
fn a_row_has_a_state_glyph_with_the_words_it_says() {
    let dom = drive().with_state(SidebarState::Expanded).dom();
    let glyphs = all(&dom, SIDEBAR_STATUS_ICON_CLASS);
    assert_eq!(glyphs.len(), 1, "only the row that has a state");
    // the button around the glyph says the words once; the glyph is its picture
    let button = all(&dom, SIDEBAR_STATUS_BUTTON_CLASS)[0];
    let spoken = button.root.get_accessibility_info().expect("a name");
    assert_eq!(spoken.accessibility_name.as_ref().map(|n| n.as_str()), Some("Connected"));
    let picture = glyphs[0].root.get_accessibility_info().expect("an info");
    assert_eq!(picture.role, AccessibilityRole::Nothing, "a picture, not a second announcement");
}

#[test]
fn a_press_on_the_state_glyph_reports_the_row_and_leaves_the_row_unchosen() {
    let dom = drive().with_state(SidebarState::Expanded).dom();
    let buttons = all(&dom, SIDEBAR_STATUS_BUTTON_CLASS);
    assert_eq!(buttons.len(), 1, "only the row that has a state");
    let ev = event_on(buttons[0], EventFilter::Hover(HoverEventFilter::Click)).expect("it reports");
    assert_eq!((ev.kind, ev.index, ev.tag), (SidebarEventKind::RowStatusClicked, 0, 7));
    assert_eq!(all(buttons[0], SIDEBAR_STATUS_ICON_CLASS).len(), 1, "the glyph sits inside the target");
    let a11y = buttons[0].root.get_accessibility_info().expect("a name");
    assert_eq!(a11y.accessibility_name.as_ref().map(|n| n.as_str()), Some("Connected"));
    assert_eq!(buttons[0].root.get_tab_index(), Some(TabIndex::Auto), "the row that holds the list's Tab stop offers its button");
}

#[test]
fn the_status_button_is_as_tall_as_its_row_and_a_tab_stop_only_in_the_row_that_holds_the_stop() {
    let section = SidebarSection::create(AzString::from("Sheets"))
        .with_row(SidebarRow::create(AzString::from("One")).with_status(AzString::from("edit"), AzString::from("Sheet menu")).with_tag(1))
        .with_row(
            SidebarRow::create(AzString::from("Two"))
                .with_status(AzString::from("edit"), AzString::from("Sheet menu"))
                .with_selected(true)
                .with_tag(2),
        );
    let dom = Sidebar::create().with_section(section).with_form(FormFactor::Desktop).with_state(SidebarState::Expanded).dom();
    let buttons = all(&dom, SIDEBAR_STATUS_BUTTON_CLASS);
    assert_eq!(buttons.len(), 2);
    // the selected row holds the stop: its button is reached with the Tab key, the other's by the arrow keys over the rows
    assert_eq!(buttons[0].root.get_tab_index(), Some(TabIndex::NoKeyboardFocus));
    assert_eq!(buttons[1].root.get_tab_index(), Some(TabIndex::Auto));
    // a row with a button is no taller than a row without one: the button is the row's height
    let width_of = |d: &Dom| {
        d.root
            .style
            .iter_inline_properties()
            .filter_map(|(p, _)| match p {
                azul_css::props::property::CssProperty::Width(v) => v.get_property().map(|w| format!("{w:?}")),
                _ => None,
            })
            .last()
    };
    let width = width_of(buttons[0]).expect("a width");
    assert_eq!(width, format!("Px({ROW_HEIGHT_DESKTOP}px)"), "the button is as wide as the row is high");
}

#[test]
fn a_row_without_a_state_has_no_glyph() {
    assert!(!SidebarRow::create(AzString::from("a")).accepts_drops);
    let dom = drive().with_state(SidebarState::Expanded).dom();
    let rows = all(&dom, SIDEBAR_ROW_CLASS);
    assert!(all(rows[1], SIDEBAR_STATUS_ICON_CLASS).is_empty());
}

#[test]
fn a_right_click_on_a_row_asks_the_app_for_its_menu() {
    let dom = drive().with_state(SidebarState::Expanded).dom();
    let rows = all(&dom, SIDEBAR_ROW_CLASS);
    let ev = event_on(rows[0], EventFilter::Hover(HoverEventFilter::RightMouseUp)).expect("it reports");
    assert_eq!((ev.kind, ev.index, ev.tag), (SidebarEventKind::RowMenuRequested, 0, 7));
    let ev = event_on(rows[1], EventFilter::Hover(HoverEventFilter::RightMouseUp)).expect("it reports");
    assert_eq!((ev.kind, ev.index, ev.tag), (SidebarEventKind::RowMenuRequested, 1, 8));
}

#[test]
fn the_rails_button_asks_for_the_menu_too() {
    let dom = drive().with_state(SidebarState::Rail).dom();
    let buttons = all(&dom, SIDEBAR_BUTTON_CLASS);
    let ev = event_on(buttons[0], EventFilter::Hover(HoverEventFilter::RightMouseUp)).expect("it reports");
    assert_eq!((ev.kind, ev.tag), (SidebarEventKind::RowMenuRequested, 7));
}

#[test]
fn only_a_row_that_takes_drops_listens_for_them() {
    let dom = drive().with_state(SidebarState::Expanded).dom();
    let rows = all(&dom, SIDEBAR_ROW_CLASS);
    assert!(has_callback(rows[0], EventFilter::Hover(HoverEventFilter::DragOver)));
    assert!(has_callback(rows[0], EventFilter::Hover(HoverEventFilter::Drop)));
    assert!(!has_callback(rows[1], EventFilter::Hover(HoverEventFilter::DragOver)));
    assert!(!has_callback(rows[1], EventFilter::Hover(HoverEventFilter::Drop)));
}

#[test]
fn a_drop_on_a_row_reports_the_row() {
    let dom = drive().with_state(SidebarState::Expanded).dom();
    let rows = all(&dom, SIDEBAR_ROW_CLASS);
    let ev = event_on(rows[0], EventFilter::Hover(HoverEventFilter::Drop)).expect("it reports");
    assert_eq!((ev.kind, ev.index, ev.tag), (SidebarEventKind::RowDropped, 0, 7));
}

#[test]
fn the_rail_takes_drops_on_the_button_of_such_a_row() {
    let dom = drive().with_state(SidebarState::Rail).dom();
    let buttons = all(&dom, SIDEBAR_BUTTON_CLASS);
    assert!(has_callback(buttons[0], EventFilter::Hover(HoverEventFilter::Drop)));
    assert!(!has_callback(buttons[1], EventFilter::Hover(HoverEventFilter::Drop)));
}

#[test]
fn the_status_glyph_is_no_tab_stop_of_its_own() {
    let dom = drive().with_state(SidebarState::Expanded).dom();
    let glyph = all(&dom, SIDEBAR_STATUS_ICON_CLASS)[0];
    assert_ne!(glyph.root.get_tab_index(), Some(TabIndex::Auto));
}

fn id_of(dom: &Dom) -> Option<String> {
    dom.root
        .get_ids_and_classes()
        .as_ref()
        .iter()
        .find_map(|c| c.as_id().map(str::to_string))
}

/// A row that names a DOM id carries it - on its node in the open list and on its button in the
/// rail - so that a scenario or a test addresses the row by `#id`; a row that names none has none.
#[test]
fn a_row_carries_the_dom_id_it_was_given_in_the_list_and_in_the_rail() {
    let section = SidebarSection::create(AzString::from("Places"))
        .with_row(
            SidebarRow::create(AzString::from("Documents"))
                .with_icon(AzString::from("description"))
                .with_dom_id(AzString::from("side-documents"))
                .with_tag(1),
        )
        .with_row(SidebarRow::create(AzString::from("Pictures")).with_icon(AzString::from("image")).with_tag(2));
    let sidebar = Sidebar::create().with_section(section).with_form(FormFactor::Desktop);

    let open = sidebar.clone().with_state(SidebarState::Expanded).dom();
    let rows = all(&open, SIDEBAR_ROW_CLASS);
    assert_eq!(rows.len(), 2);
    assert_eq!(id_of(rows[0]).as_deref(), Some("side-documents"));
    assert_eq!(id_of(rows[1]), None, "no id asked for, none given");

    let rail = sidebar.with_state(SidebarState::Rail).dom();
    let buttons = all(&rail, SIDEBAR_BUTTON_CLASS);
    assert_eq!(buttons.len(), 2);
    assert_eq!(id_of(buttons[0]).as_deref(), Some("side-documents"));
    assert_eq!(id_of(buttons[1]), None);
}

#[test]
fn a_row_with_a_tooltip_keeps_its_name_and_is_described_by_the_tooltip() {
    let section = SidebarSection::create(AzString::from("Documents"))
        .with_row(SidebarRow::create(AzString::from("Budget")).with_tooltip(AzString::from("Budget, Unsaved changes")).with_tag(1))
        .with_row(SidebarRow::create(AzString::from("Plain")).with_tag(2))
        .with_row(SidebarRow::create(AzString::from("Same")).with_tooltip(AzString::from("Same")).with_tag(3));
    let dom = Sidebar::create().with_section(section).with_form(FormFactor::Desktop).with_state(SidebarState::Expanded).dom();
    let rows = all(&dom, SIDEBAR_ROW_CLASS);
    let info = |i: usize| rows[i].root.get_accessibility_info().expect("a name").clone();
    assert_eq!(info(0).accessibility_name.as_ref().map(|n| n.as_str()), Some("Budget"), "the name stays the label");
    assert_eq!(info(0).description.as_ref().map(|d| d.as_str()), Some("Budget, Unsaved changes"));
    assert!(info(1).description.is_none(), "no tooltip: nothing to add");
    assert!(info(2).description.is_none(), "a tooltip that is the label adds nothing");
}
