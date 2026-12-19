//! The page view: one card per page with the cells that fall on it, a chart picked, moved, sized and taken away on its page. No window.

use std::path::PathBuf;

use azul::vec::{AdornerFrameVec, AdornerGuideVec, U32Vec};

use super::*;
use crate::worker::{CellView, Snapshot};

fn texts(dom: &Dom, out: &mut Vec<String>) {
    if let Some(t) = dom.root.node_type.get_text().into_option() {
        out.push(t.as_str().to_string());
    }
    for child in dom.children.as_slice() {
        texts(child, out);
    }
}

fn text_cell(row: i32, column: i32, shown: &str, kind: ValueKind) -> CellView {
    CellView { row, column, formatted: shown.to_string(), input: shown.to_string(), kind, style: 0 }
}

/// A sheet of 40 rows and 3 columns (two pages of rows) with a chart anchored at C3.
fn state() -> AppState {
    let _words = crate::l10n::in_english();
    let mut s = AppState::new(PathBuf::from("data"));
    s.cache = std::sync::Arc::new(crate::ViewCache::of(Snapshot {
        cells: vec![
            text_cell(1, 1, "Month", ValueKind::Text),
            text_cell(2, 1, "Jan", ValueKind::Text),
            text_cell(2, 2, "10", ValueKind::Number),
            text_cell(30, 1, "Far", ValueKind::Text),
        ],
        extent: (40, 3),
        ..Snapshot::default()
    }));
    charts::add(&mut s.charts, 0, (3, 3), (1, 1, 2, 2)).expect("room for a chart");
    s
}

fn said(dom: &Dom) -> Vec<String> {
    let mut out = Vec::new();
    texts(dom, &mut out);
    out
}

fn event(kind: SelectionAdornerEventKind, handle: AdornerHandle, frame: Option<Frame>) -> SelectionAdornerEvent {
    SelectionAdornerEvent {
        frames: AdornerFrameVec::from_vec(
            frame
                .map(|f| AdornerFrame { x: f.x, y: f.y, width: f.width, height: f.height, rotation: 0.0 })
                .into_iter()
                .collect(),
        ),
        guides: AdornerGuideVec::from_vec(Vec::new()),
        indices: U32Vec::from_vec(vec![0]),
        x: 0.0,
        y: 0.0,
        kind,
        handle,
        shift: false,
        ctrl: false,
    }
}

#[test]
fn a_page_is_scaled_to_the_height_of_the_strip_and_a_phones_to_its_width() {
    let mut s = state();
    s.window = (1280.0, 800.0);
    let desktop = scale_of(&s);
    assert!((desktop - (680.0 - 24.0 - 32.0) / 794.0).abs() < 0.001, "{desktop}");
    s.zoom = 200;
    assert!(scale_of(&s) > desktop, "the zoom of the View tab enlarges the pages");
    s.zoom = 100;
    s.phone = true;
    s.window = (412.0, 915.0);
    assert!((scale_of(&s) - (412.0 - 32.0) / 1123.0).abs() < 0.001);
}

#[test]
fn the_strip_has_a_card_for_every_page_that_says_which_page_it_is() {
    let _words = crate::l10n::in_english();
    let s = state();
    let app = RefAny::new(AppState::new(PathBuf::from("data")));
    let said = said(&strip(&s, &app));
    assert!(said.contains(&"Page 1 of 2".to_string()), "{said:?}");
    assert!(said.contains(&"Page 2 of 2".to_string()), "{said:?}");
}

#[test]
fn the_cells_stand_on_the_page_that_holds_them_and_an_empty_cell_has_no_node() {
    let s = state();
    let layout = layout_of(&s);
    let on_sheet = sheet_charts(&s);
    let first = said(&page_dom(&s, &layout.page(0), &on_sheet, &[], 0.5));
    assert_eq!(first, vec!["Month".to_string(), "Jan".to_string(), "10".to_string()]);
    let second = said(&page_dom(&s, &layout.page(1), &on_sheet, &[], 0.5));
    assert_eq!(second, vec!["Far".to_string()], "row 30 is on the second page");
}

#[test]
fn pressing_a_chart_opens_it_in_the_drawer_and_the_sidebar_stays_as_it_was() {
    let mut s = state();
    let before = s.sidebar;
    act(&mut s, 0, 0, Gesture::Pick);
    assert_eq!(s.chart_open, Some(s.charts[0].id));
    assert_eq!(s.panel, crate::Panel::Chart, "the drawer at the right of the grid");
    assert_eq!(s.sidebar, before);
}

#[test]
fn a_chart_moved_and_sized_keeps_its_frame_as_an_offset_from_its_anchor_and_is_saved_when_let_go() {
    let mut s = state();
    s.doc.dirty = false;
    let frame = Frame { x: 500.0, y: 200.0, width: 400.0, height: 260.0 };
    act(&mut s, 0, 0, Gesture::Frame { frame, done: false });
    assert!(!s.doc.dirty, "a drag in progress is not a change to keep yet");
    let chart = &s.charts[0];
    assert_eq!((chart.page_dx, chart.page_dy, chart.page_width, chart.page_height), (152, 77, 400, 260));
    act(&mut s, 0, 0, Gesture::Frame { frame, done: true });
    assert!(s.doc.dirty);
}

#[test]
fn a_chart_cannot_be_dragged_off_its_page() {
    let mut s = state();
    act(&mut s, 0, 0, Gesture::Frame { frame: Frame { x: 5000.0, y: -300.0, width: 400.0, height: 260.0 }, done: true });
    let layout = layout_of(&s);
    let (page, frame) = page_layout::frame_of(&s.charts[0], &layout);
    assert_eq!(page, 0);
    assert!(frame.x + frame.width <= PAGE_WIDTH - MARGIN + 0.01 && frame.y >= MARGIN);
}

#[test]
fn delete_takes_the_chart_away_and_closes_its_view() {
    let mut s = state();
    act(&mut s, 0, 0, Gesture::Pick);
    act(&mut s, 0, 0, Gesture::Remove);
    assert!(s.charts.is_empty());
    assert_eq!(s.chart_open, None);
}

#[test]
fn a_gesture_on_a_page_without_that_chart_changes_nothing() {
    let mut s = state();
    let before = s.charts.clone();
    act(&mut s, 1, 0, Gesture::Remove);
    act(&mut s, 0, 5, Gesture::Remove);
    assert_eq!(s.charts, before);
}

#[test]
fn the_pointer_of_the_adorner_is_read_as_what_it_means_and_a_turn_of_the_rotate_handle_as_nothing() {
    let frame = Frame { x: 100.0, y: 120.0, width: 300.0, height: 200.0 };
    let pick = event(SelectionAdornerEventKind::Select, AdornerHandle::Body, None);
    assert_eq!(gesture_of(&pick), Some((0, Gesture::Pick)));
    let drag = event(SelectionAdornerEventKind::Transform, AdornerHandle::BottomRight, Some(frame));
    assert_eq!(gesture_of(&drag), Some((0, Gesture::Frame { frame, done: false })));
    let drop = event(SelectionAdornerEventKind::Commit, AdornerHandle::Body, Some(frame));
    assert_eq!(gesture_of(&drop), Some((0, Gesture::Frame { frame, done: true })));
    let turn = event(SelectionAdornerEventKind::Commit, AdornerHandle::Rotate, Some(frame));
    assert_eq!(gesture_of(&turn), None);
    let key = event(SelectionAdornerEventKind::Delete, AdornerHandle::Canvas, None);
    assert_eq!(gesture_of(&key), Some((0, Gesture::Remove)));
    let marquee = event(SelectionAdornerEventKind::Marquee, AdornerHandle::Canvas, Some(frame));
    assert_eq!(gesture_of(&marquee), None);
}

/// The WCAG contrast of two `#rrggbb` colours.
fn contrast(a: &str, b: &str) -> f64 {
    let lum = |hex: &str| {
        let channel = |at: usize| {
            let v = f64::from(u8::from_str_radix(&hex[at..at + 2], 16).expect("a hex pair")) / 255.0;
            if v <= 0.039_28 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * channel(1) + 0.7152 * channel(3) + 0.0722 * channel(5)
    };
    let (hi, lo) = (lum(a).max(lum(b)), lum(a).min(lum(b)));
    (hi + 0.05) / (lo + 0.05)
}

#[test]
fn the_caption_under_a_page_reads_on_the_grey_desk() {
    // the desk's grey, as the stylesheet of the strip writes it
    let ground = GROUND.split("background: ").nth(1).and_then(|rest| rest.get(..7)).expect("the desk's colour");
    assert_eq!(ground, "#8f8f8f");
    let ratio = contrast(CAPTION_INK, ground);
    assert!(ratio >= 4.5, "12 px text needs 4.5 to 1, the caption has {ratio:.2}");
    assert!(contrast("#ffffff", ground) < 4.5, "premise: the white it was is below the line");
}

#[test]
fn a_text_on_a_page_runs_on_over_the_empty_cells_to_its_right_and_stops_at_the_next_text() {
    let filled = [true, false, false, true, false];
    let empty = |k: i32| !filled[usize::try_from(k).expect("a column of the page")];
    assert_eq!(columns_covered(5, 0, empty), 3, "A, then B and C are empty, D holds a text");
    assert_eq!(columns_covered(5, 1, empty), 2, "from B: itself and C");
    assert_eq!(columns_covered(5, 3, empty), 2, "D runs on over E, the last column of the page");
    assert_eq!(columns_covered(5, 4, empty), 1, "the last column covers itself");
}
