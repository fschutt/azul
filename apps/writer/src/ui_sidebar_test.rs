//! What the sidebar lists: the open documents with their pies and icons, the outline, the pages,
//! the styles and the rail's quick access.

use std::path::PathBuf;

use azul::widgets::{SidebarCollab, SidebarQuickState, SidebarRow};

use azul_appkit::docs;

use super::*;
use crate::model::DocumentModel;

fn state() -> AppState {
    let _words = crate::l10n::in_english();
    AppState::new(RefAny::new(()), PathBuf::from("data"), false)
}

fn saved(id: &str, markdown: &str) -> DocumentModel {
    let mut doc = DocumentModel::from_markdown(id.to_string(), markdown);
    doc.saved = doc.markdown();
    doc
}

fn titles(sidebar: &Sidebar) -> Vec<String> {
    sidebar.sections.as_slice().iter().map(|s| s.title.as_str().to_string()).collect()
}

fn rows_of(sidebar: &Sidebar, section: usize) -> Vec<SidebarRow> {
    sidebar.sections.as_slice()[section].rows.as_slice().to_vec()
}

#[test]
fn with_nothing_open_the_sidebar_is_the_list_of_open_documents_and_its_new_row_alone() {
    let _words = crate::l10n::in_english();
    let sidebar = build(&state(), &RefAny::new(()));
    assert_eq!(titles(&sidebar), vec!["Open documents"]);
    let rows = rows_of(&sidebar, 0);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].label.as_str(), "New or open");
    assert_eq!(rows[0].tag, docs::NEW_TAG);
    assert!(sidebar.statuses.as_slice().is_empty(), "no document: no status");
}

#[test]
fn every_open_document_is_a_row_with_its_save_as_a_dot_on_its_icon() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.open.push(saved("a", "# Alpha\n"));
    st.open.push(saved("b", "# Beta\n"));
    st.open[1].collab = true;
    st.active = 1;
    let sidebar = build(&st, &RefAny::new(()));
    let rows = rows_of(&sidebar, 0);
    assert_eq!(rows.len(), 3, "two documents and the New row");
    assert_eq!(rows[0].label.as_str(), "Alpha");
    assert_eq!(rows[1].label.as_str(), "Beta");
    assert_eq!(rows[0].tag, docs::doc_tag(0));
    assert_eq!(rows[1].tag, docs::doc_tag(1));
    assert!(!rows[0].selected && rows[1].selected, "the shown document is the selected row");
    assert!(rows[0].has_pie() && rows[1].has_pie(), "a saved document carries the green dot on its icon");
    assert!(rows[0].pie_tone == azul::widgets::PieTone::Good && rows[1].pie_tone == azul::widgets::PieTone::Good);
    assert_eq!(rows[0].collab, SidebarCollab::None, "a document that is not shared carries no invitation");
    assert_eq!(rows[1].collab, SidebarCollab::On, "a shared one carries the people glyph");
    assert_eq!(rows[0].tooltip.as_str(), "Alpha, Saved", "the state stays in the name the rail and a long press say");
    assert!(rows[0].is_rail_button() && rows[1].is_rail_button(), "the rail keeps the documents' icons");
}

#[test]
fn a_document_with_changes_has_a_yellow_dot_and_a_saved_one_a_green_dot() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.open.push(saved("a", "# Alpha\n"));
    st.open.push(DocumentModel::from_doc(
        "b".to_string(),
        azul::widgets::RichTextDoc::create_from_markdown("# Typed\n\nwords no file has\n"),
        String::new(),
    ));
    let sidebar = build(&st, &RefAny::new(()));
    let rows = rows_of(&sidebar, 0);
    assert_eq!(rows[0].pie_tone, azul::widgets::PieTone::Good, "saved: green");
    assert_eq!(rows[1].pie_tone, azul::widgets::PieTone::Warning, "unsaved changes: yellow");
    assert_eq!(rows[1].tooltip.as_str(), "Typed, Unsaved changes", "and the state is in words under the pointer");
}

#[test]
fn the_outline_lists_the_headings_and_a_document_without_one_has_no_outline_section() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.open.push(saved("a", "# Title\n\ntext\n\n## One\n\nmore\n\n## Two\n"));
    let sidebar = build(&st, &RefAny::new(()));
    assert_eq!(titles(&sidebar), vec!["Open documents", "Outline"]);
    let outline = rows_of(&sidebar, 1);
    let labels: Vec<&str> = outline.iter().map(|r| r.label.as_str()).collect();
    assert_eq!(labels, vec!["Title", "One", "Two"]);
    assert_eq!(outline[1].depth, 1);
    assert!(outline.iter().all(|r| !r.is_rail_button()), "an outline row is no button of the rail");

    st.open[0] = saved("a", "just words\n");
    assert_eq!(titles(&build(&st, &RefAny::new(()))), vec!["Open documents"]);
}

#[test]
fn the_pages_are_listed_in_the_page_layout_only() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.open.push(saved("a", "# Title\n\ntext\n"));
    assert!(!titles(&build(&st, &RefAny::new(()))).contains(&"Pages".to_string()), "the flow has no pages");
    st.view = View::Pages;
    let sidebar = build(&st, &RefAny::new(()));
    assert!(titles(&sidebar).contains(&"Pages".to_string()));
    let at = titles(&sidebar).iter().position(|t| t == "Pages").expect("a Pages section");
    let rows = rows_of(&sidebar, at);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].label.as_str(), "Page 1");
    assert!(rows[0].selected);
}

#[test]
fn the_styles_are_the_home_tabs_gallery_and_no_section_of_the_sidebar() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.open.push(saved("a", "## Heading\n"));
    st.view = View::Pages;
    let sidebar = build(&st, &RefAny::new(()));
    assert_eq!(titles(&sidebar), vec!["Open documents", "Outline", "Pages"], "no Styles section in the flow or in the pages");
}

#[test]
fn the_sidebars_tools_are_the_view_switch_the_outline_the_zoom_the_settings_and_about() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.open.push(saved("a", "# Alpha\n"));
    let sidebar = build(&st, &RefAny::new(()));
    let quick = sidebar.quick_access.as_slice();
    assert_eq!(quick.len(), 7, "the view switch, the outline, three zoom tools, the settings, About");
    assert_eq!(quick.first().map(|q| q.tag), Some(VIEW_TAG), "the view switch is the top button");
    assert_eq!(quick.get(1).map(|q| q.tag), Some(OUTLINE_TAG));
    assert_eq!(quick.get(5).map(|q| q.tag), Some(SETTINGS_TAG));
    assert_eq!(VIEW_TAG, flow::TAG_LIMIT, "the app's own tags start at the limit");
}

#[test]
fn a_phones_rail_has_undo() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.phone = true;
    st.open.push(saved("a", "# Alpha\n"));
    let sidebar = build(&st, &RefAny::new(()));
    assert_eq!(sidebar.quick_access.as_slice().last().map(|q| Quick::of_tag(q.tag)), Some(Some(Quick::Undo)));
}

#[test]
fn a_short_phone_keeps_every_tool_of_the_app() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.phone = true;
    st.open.push(saved("a", "# Alpha\n"));
    let note = azul_appkit::rail_budget_rules::RailNote::default();
    for budget in [0, 1, 3, 5] {
        let kept = azul_appkit::rail_budget::fit_to(build(&st, &RefAny::new(())), OWN_QUICK, budget, "AzWriter", &note);
        assert_eq!(kept.quick_access.as_slice().len(), OWN_QUICK - 1, "with nothing to do again, a budget of {budget}");
    }
}

#[test]
fn the_view_switch_names_the_view_a_tap_goes_to_and_is_lit_while_the_pages_show() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    let flow_switch = kit_sidebar::tool(&view_switch(&st));
    assert_eq!(flow_switch.label.as_str(), "Page layout", "in the flow, the tap goes to the pages");
    assert_eq!(flow_switch.state, SidebarQuickState::Off);
    st.view = View::Pages;
    let pages_switch = kit_sidebar::tool(&view_switch(&st));
    assert_eq!(pages_switch.label.as_str(), "Flow", "in the pages, the tap goes back to the flow");
    assert_eq!(pages_switch.state, SidebarQuickState::On);
}

#[test]
fn with_no_document_every_tool_of_the_sidebar_stays_available() {
    let _words = crate::l10n::in_english();
    let sidebar = build(&state(), &RefAny::new(()));
    let quick = sidebar.quick_access.as_slice();
    assert!(quick.iter().all(|q| q.state != SidebarQuickState::Disabled), "the view, the outline, the zoom and the settings need no text");
}

#[test]
fn the_sidebar_has_no_status_slot_the_save_is_a_dot_and_the_page_count_is_not_there() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.open.push(saved("a", "# Alpha\n"));
    let sidebar = build(&st, &RefAny::new(()));
    assert!(sidebar.statuses.as_slice().is_empty(), "no Sync beside the list and no page count");
}

#[test]
fn the_sidebar_starts_where_the_state_says() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.open.push(saved("a", "# Alpha\n"));
    st.sidebar = SidebarState::Expanded;
    assert_eq!(build(&st, &RefAny::new(())).state, SidebarState::Expanded);
    st.sidebar = SidebarState::Rail;
    assert_eq!(build(&st, &RefAny::new(())).state, SidebarState::Rail);
}
