//! The document area: the flow by default, the page layout where it was asked for and a sheet fits,
//! the placeholder of a blank page.

use super::{fit_zoom, layout_for, Area, Layout, PREVIEW_SIDE};
use crate::app::View;

#[test]
fn the_text_flows_by_default_and_everywhere_unless_the_page_layout_was_asked_for() {
    for (phone, width) in [(false, 1920.0), (true, 411.0), (false, 411.0)] {
        assert_eq!(layout_for(View::Flow, phone, width, 1.0), Layout::Flow, "the flow is the flow on any window");
    }
    assert_eq!(View::default(), View::Flow);
}

#[test]
fn a_phone_shows_the_pages_as_a_preview_that_fits_its_width() {
    // An A4 sheet is 794 px at 100 %: the phone shows it scaled to the window, read-only.
    for width in [411.0, 360.0, 394.0] {
        let Layout::Sheets { zoom, preview } = layout_for(View::Pages, true, width, 1.0) else {
            panic!("a phone shows sheets when the page layout was asked for");
        };
        assert!(preview, "a phone's pages are a preview");
        assert!((zoom * 794.0 + 2.0 * PREVIEW_SIDE - width).abs() < 0.01, "the sheet fills the width: {zoom} at {width}");
    }
    assert!((fit_zoom(394.0) - 0.481).abs() < 0.001, "394 px beside the rail: about half a sheet");
}

#[test]
fn the_preview_zoom_is_held_between_a_thumbnail_and_the_sheet() {
    assert!((fit_zoom(40.0) - 0.2).abs() < f32::EPSILON, "a window with no room: not a sheet narrower than a thumbnail");
    assert!((fit_zoom(3000.0) - 1.0).abs() < f32::EPSILON, "a wide one: never larger than the sheet");
}

#[test]
fn a_window_wide_enough_for_the_sheet_shows_the_page_layout_that_was_asked_for() {
    assert_eq!(layout_for(View::Pages, false, 1280.0, 1.0), Layout::Sheets { zoom: 1.0, preview: false });
    assert_eq!(layout_for(View::Pages, false, 842.0, 1.0), Layout::Sheets { zoom: 1.0, preview: false }, "794 px of sheet and 48 of canvas");
    assert_eq!(layout_for(View::Pages, false, 841.0, 1.0), Layout::Flow, "a narrow window that is no phone keeps the flow");
}

#[test]
fn zooming_in_makes_the_sheet_wider_and_a_window_that_held_it_may_not() {
    assert_eq!(layout_for(View::Pages, false, 1280.0, 1.0), Layout::Sheets { zoom: 1.0, preview: false });
    assert_eq!(layout_for(View::Pages, false, 1280.0, 1.6), Layout::Flow, "1270 px of sheet and 48 of canvas");
}

#[test]
fn a_phones_flow_has_a_gutter_of_ten_and_a_desktops_keeps_the_kits_margin() {
    use azul_appkit::flow::FlowOptions;

    use super::{flow_gutter, PHONE_GUTTER};
    assert!((PHONE_GUTTER - 10.0).abs() < f32::EPSILON);
    let phone = FlowOptions { margin: flow_gutter(true), phone: true, ..FlowOptions::default() };
    assert!((phone.margin_px() - 10.0).abs() < f32::EPSILON, "the kit takes the phone's own gutter, not its 20");
    let desktop = FlowOptions { margin: flow_gutter(false), phone: false, ..FlowOptions::default() };
    assert!((desktop.margin_px() - azul_appkit::flow_rules::MARGIN_DESKTOP).abs() < f32::EPSILON, "no gutter of AzWriter's own: the kit's default");
    // the room under the last line is the gutter and the keyboard's lift
    let lifted = FlowOptions { lift: 300.0, ..phone };
    assert!((lifted.bottom_px() - 310.0).abs() < f32::EPSILON);
}

#[test]
fn the_view_a_person_chose_is_kept_by_name_and_only_a_window_that_holds_a_sheet_takes_or_keeps_it() {
    use super::{holds_a_sheet, view_name, view_named, VIEW_KEY};
    assert_eq!(VIEW_KEY, "writer.view");
    for view in [View::Flow, View::Pages] {
        assert_eq!(view_named(Some(view_name(view))), Some(view), "{view:?} comes back as it went");
    }
    assert_eq!(view_named(None), None, "nothing kept: the flow, the default, stays");
    assert_eq!(view_named(Some("")), None);
    assert_eq!(view_named(Some("Pages ")), None, "a value that is no view is none, never a crash");
    assert!(holds_a_sheet(1280.0, 1.0));
    assert!(holds_a_sheet(842.0, 1.0), "794 px of sheet and 48 of canvas");
    assert!(!holds_a_sheet(841.0, 1.0));
    assert!(!holds_a_sheet(412.0, 1.0), "a phone: the two layouts are no choice there");
    assert!(!holds_a_sheet(1280.0, 1.6), "zoomed in, the same window no longer holds a sheet");
}

#[test]
fn only_a_blank_document_says_where_to_write() {
    use super::shows_placeholder;
    assert!(shows_placeholder(0, 1), "a new document: no word, its one empty block");
    assert!(shows_placeholder(0, 0));
    assert!(!shows_placeholder(1, 1), "the first word takes the placeholder away");
    assert!(!shows_placeholder(0, 2), "two blocks (a heading, a table) are not blank even without a word");
}

#[test]
fn an_area_is_plain_data_about_its_window() {
    let area = Area { width: 411.0, phone: true, lift: 300.0 };
    assert_eq!(area, Area { lift: 300.0, ..area });
    assert_ne!(area, Area { phone: false, ..area });
}

mod structure {
    use std::path::PathBuf;

    use azul::{callbacks::RefAny, dom::Dom, widgets::RichTextDoc};

    use super::super::Area;
    use crate::{
        app::{AppState, View},
        model::DocumentModel,
        pages::document_area,
    };

    const PLACEHOLDER: &str = "Start writing...";

    fn state(markdown: &str) -> AppState {
        let _words = crate::l10n::in_english();
        let mut st = AppState::new(RefAny::new(()), PathBuf::from("data"), false);
        st.open.push(DocumentModel::from_doc(
            crate::model::new_document_id(),
            RichTextDoc::create_from_markdown(markdown),
            String::new(),
        ));
        st
    }

    fn phone() -> Area {
        Area { width: 411.0, phone: true, lift: 0.0 }
    }

    fn desktop() -> Area {
        Area { width: 1280.0, phone: false, lift: 0.0 }
    }

    /// Every text and every hint under `dom` (itself first).
    fn texts(dom: &Dom, out: &mut Vec<String>) {
        if let Some(t) = dom.root.node_type.get_text().into_option() {
            out.push(t.as_str().to_string());
        }
        out.extend(dom.root.get_attributes().as_ref().iter().filter_map(|attribute| match attribute {
            azul::dom::AttributeType::Placeholder(hint) => Some(hint.as_str().to_string()),
            _ => None,
        }));
        for child in dom.children.as_ref() {
            texts(child, out);
        }
    }

    fn says_where_to_write(dom: &Dom) -> bool {
        let mut all = Vec::new();
        texts(dom, &mut all);
        all.iter().any(|t| t == PLACEHOLDER)
    }

    #[test]
    fn a_blank_documents_phone_page_is_one_page_that_says_where_to_write() {
        let _words = crate::l10n::in_english();
        let dom = document_area(&RefAny::new(()), &state(""), phone());
        assert_eq!(dom.children.as_ref().len(), 1, "one page in the scroller: the page of a writer");
        assert!(says_where_to_write(&dom), "it says Start writing...");
    }

    #[test]
    fn a_document_with_text_has_no_placeholder() {
        let _words = crate::l10n::in_english();
        let dom = document_area(&RefAny::new(()), &state("Dear Ada,\n\nthe engine is ready."), phone());
        assert_eq!(dom.children.as_ref().len(), 1, "the page is still the one page");
        assert!(!says_where_to_write(&dom), "the text is the page now");
    }

    #[test]
    fn the_flow_of_a_blank_document_on_a_desktop_says_where_to_write_too() {
        let _words = crate::l10n::in_english();
        let dom = document_area(&RefAny::new(()), &state(""), desktop());
        assert_eq!(dom.children.as_ref().len(), 1);
        assert!(says_where_to_write(&dom));
    }

    #[test]
    fn the_page_layout_of_a_blank_document_has_no_overlay() {
        let _words = crate::l10n::in_english();
        // a wide window with the page layout asked for shows the A4 sheet, with the caret of the focused editor
        let mut st = state("");
        st.view = View::Pages;
        let dom = document_area(&RefAny::new(()), &st, desktop());
        assert!(!says_where_to_write(&dom));
    }

    /// The first `.az-rich-text` host or editing host of `dom`, at any depth, as the nodes that are contenteditable.
    fn editable_hosts(dom: &Dom) -> usize {
        usize::from(dom.root.is_contenteditable()) + dom.children.as_ref().iter().map(editable_hosts).sum::<usize>()
    }

    const TWO_PAGES: &str = "one\n\n<!-- pagebreak -->\n\ntwo\n";

    #[test]
    fn the_phones_page_preview_has_a_read_only_sheet_per_page_and_no_text_to_type_in() {
        let _words = crate::l10n::in_english();
        let mut st = state(TWO_PAGES);
        st.view = View::Pages;
        st.open[0].pages = crate::paginate::Pages { generation: 1, starts: vec![(0, 0), (2, 0)] };
        st.open[0].generation = 1;
        let dom = document_area(&RefAny::new(()), &st, phone());
        assert_eq!(dom.children.as_ref().len(), 2, "one sheet per page");
        assert_eq!(editable_hosts(&dom), 0, "a preview is read-only: a tap leaves it, it never types");
    }

    #[test]
    fn the_desktops_page_layout_keeps_its_editing_pages() {
        let _words = crate::l10n::in_english();
        let mut st = state(TWO_PAGES);
        st.view = View::Pages;
        st.open[0].pages = crate::paginate::Pages { generation: 1, starts: vec![(0, 0), (2, 0)] };
        st.open[0].generation = 1;
        let dom = document_area(&RefAny::new(()), &st, desktop());
        assert_eq!(dom.children.as_ref().len(), 2);
        assert_eq!(editable_hosts(&dom), 2, "every sheet is an editing page of the one document");
    }

    #[test]
    fn no_open_document_is_the_empty_state_with_its_action() {
        let _words = crate::l10n::in_english();
        let st = AppState::new(RefAny::new(()), PathBuf::from("data"), false);
        let dom = document_area(&RefAny::new(()), &st, desktop());
        let mut all = Vec::new();
        texts(&dom, &mut all);
        assert!(all.iter().any(|t| t == "No document is open"), "{all:?}");
    }

    #[test]
    fn with_nothing_to_say_the_window_has_no_bar_at_its_foot() {
        let st = state("Some words.");
        let dom = crate::pages::status_bar(&RefAny::new(()), &st, false);
        assert!(dom.children.as_ref().is_empty(), "no job, no notice, no save: no bar");
    }
}
