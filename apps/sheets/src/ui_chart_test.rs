//! The chart view: its types, what each control changes in the chart's record, the chart anchored where the person stands, and the size of
//! the chart in the drawer and in the sidebar. No window.

use std::path::PathBuf;

use super::*;
use crate::worker::{CellView, Snapshot, ValueKind};

fn texts(dom: &Dom, out: &mut Vec<String>) {
    if let Some(t) = dom.root.node_type.get_text().into_option() {
        out.push(t.as_str().to_string());
    }
    for child in dom.children.as_slice() {
        texts(child, out);
    }
}

fn state_with(cells: Vec<CellView>) -> AppState {
    let _words = crate::l10n::in_english();
    let mut s = AppState::new(PathBuf::from("data"));
    s.cache = std::sync::Arc::new(crate::ViewCache::of(Snapshot {
        cells,
        ..Snapshot::default()
    }));
    s
}

fn number(row: i32, column: i32, shown: &str) -> CellView {
    CellView {
        row,
        column,
        formatted: shown.to_string(),
        input: shown.to_string(),
        kind: ValueKind::Number,
        style: 0,
    }
}

fn text_of(dom: &Dom) -> Vec<String> {
    let mut said = Vec::new();
    texts(dom, &mut said);
    said
}

/// A state with a small table in A1:B4 (names down the side, numbers beside) and the cursor on B2.
fn state_with_table() -> AppState {
    let mut s = state_with(vec![
        CellView { row: 1, column: 1, formatted: "Month".into(), input: "Month".into(), kind: ValueKind::Text, style: 0 },
        CellView { row: 1, column: 2, formatted: "Sales".into(), input: "Sales".into(), kind: ValueKind::Text, style: 0 },
        CellView { row: 2, column: 1, formatted: "Jan".into(), input: "Jan".into(), kind: ValueKind::Text, style: 0 },
        number(2, 2, "10"),
        CellView { row: 3, column: 1, formatted: "Feb".into(), input: "Feb".into(), kind: ValueKind::Text, style: 0 },
        number(3, 2, "20"),
        CellView { row: 4, column: 1, formatted: "Mar".into(), input: "Mar".into(), kind: ValueKind::Text, style: 0 },
        number(4, 2, "30"),
    ]);
    let at = crate::to_cell(crate::engine::CellAddr::new(0, 2, 2));
    s.view.active = at;
    s.view.anchor = at;
    s.view.ranges = azul::vec::CellGridRangeVec::from_vec(vec![azul::widgets::CellGridRange { first: at, last: at }]);
    s
}

#[test]
fn the_view_offers_every_type_of_the_chart_widget_once_in_the_order_of_the_records_names() {
    let _words = crate::l10n::in_english();
    let kinds: Vec<ChartKind> = KINDS.iter().map(|(kind, _, _)| *kind).collect();
    for (i, a) in kinds.iter().enumerate() {
        assert!(!kinds[i + 1..].contains(a), "{a:?} is offered twice");
    }
    assert_eq!(kinds.len(), 7);
    assert_eq!(KINDS.len(), KIND_NAMES.len());
    for (_, key, icon) in &KINDS {
        assert!(key.starts_with("azsheets-chart-kind-"));
        assert!(!icon.is_empty());
    }
    let columns = ChartSpec::default();
    assert_eq!(kind_of(&columns), ChartKind::Bar, "columns, as in every spreadsheet");
    let donut = ChartSpec { kind: "donut".into(), ..ChartSpec::default() };
    assert_eq!(kind_of(&donut), ChartKind::Donut);
}

#[test]
fn a_new_chart_is_anchored_at_the_selected_cell_and_draws_the_block_of_cells_around_it() {
    let _words = crate::l10n::in_english();
    let mut s = state_with_table();
    let id = open_or_add(&mut s).expect("room for a chart");
    let spec = charts::find(&s.charts, id).unwrap();
    assert_eq!((spec.row, spec.column), (2, 2), "the bubble is at the bottom right corner of the selected cell");
    assert_eq!((spec.first_row, spec.first_column, spec.last_row, spec.last_column), (1, 1, 4, 2));
    assert!(s.doc.dirty, "the chart is saved with the workbook");
    assert_eq!(open_or_add(&mut s), Some(id), "the cell has its chart: it opens, no second one is added");
    assert_eq!(s.charts.len(), 1);
}

#[test]
fn a_selected_range_is_what_the_new_chart_draws() {
    let _words = crate::l10n::in_english();
    let mut s = state_with_table();
    s.view.ranges = azul::vec::CellGridRangeVec::from_vec(vec![crate::to_range(CellArea::spanning(0, 2, 1, 3, 2))]);
    let id = open_or_add(&mut s).unwrap();
    let spec = charts::find(&s.charts, id).unwrap();
    assert_eq!((spec.first_row, spec.first_column, spec.last_row, spec.last_column), (2, 1, 3, 2));
}

#[test]
fn each_control_changes_the_chart_it_belongs_to_and_the_workbook_has_unwritten_changes() {
    let _words = crate::l10n::in_english();
    let mut s = state_with_table();
    let id = open_or_add(&mut s).unwrap();
    s.doc.dirty = false;
    apply(&mut s, id, Change::Kind(5));
    assert_eq!(charts::find(&s.charts, id).unwrap().kind, "pie");
    apply(&mut s, id, Change::Palette(3));
    assert_eq!(charts::find(&s.charts, id).unwrap().palette, 3);
    apply(&mut s, id, Change::ByRows(true));
    assert!(charts::find(&s.charts, id).unwrap().by_rows);
    apply(&mut s, id, Change::Legend(false));
    apply(&mut s, id, Change::Grid(false));
    let spec = charts::find(&s.charts, id).unwrap();
    assert!(!spec.legend && !spec.grid);
    assert!(s.doc.dirty);
    apply(&mut s, id, Change::Kind(99));
    assert_eq!(charts::find(&s.charts, id).unwrap().kind, "donut", "a type past the list is the last one");
    apply(&mut s, id, Change::Palette(250));
    assert_eq!(charts::find(&s.charts, id).unwrap().palette_index(), charts::PALETTES - 1);
}

#[test]
fn the_cross_closes_the_view_and_keeps_the_chart_and_delete_takes_it_away() {
    let _words = crate::l10n::in_english();
    let mut s = state_with_table();
    let id = open_or_add(&mut s).unwrap();
    s.chart_open = Some(id);
    s.panel = crate::Panel::Chart;
    s.doc.dirty = false;
    apply(&mut s, id, Change::Close);
    assert_eq!(s.chart_open, None);
    assert_eq!(s.panel, crate::Panel::None);
    assert_eq!(s.charts.len(), 1);
    assert!(!s.doc.dirty, "closing leaves the workbook as it was");
    s.chart_open = Some(id);
    apply(&mut s, id, Change::Delete);
    assert!(s.charts.is_empty());
    assert_eq!(s.chart_open, None);
    assert!(s.doc.dirty);
}

#[test]
fn the_body_draws_the_chart_then_only_the_options_of_this_chart() {
    let _words = crate::l10n::in_english();
    let mut s = state_with_table();
    let id = open_or_add(&mut s).unwrap();
    s.chart_open = Some(id);
    let said = text_of(&body(&s, &RefAny::new(())).expect("the body of the open chart"));
    for word in ["Colors", "Series", "Legend", "Gridlines", "Delete"] {
        assert!(said.iter().any(|t| t == word), "{word} is not in {said:?}");
    }
    for gone in ["Type", "Insert", "Export as PDF"] {
        assert!(!said.iter().any(|t| t == gone), "{gone} left the drawer: {said:?}");
    }
    // a pie has no axes, so it has no gridlines to switch
    apply(&mut s, id, Change::Kind(5));
    let said = text_of(&body(&s, &RefAny::new(())).unwrap());
    assert!(!said.iter().any(|t| t == "Gridlines"), "{said:?}");
    assert!(said.iter().any(|t| t == "Legend"));
}

#[test]
fn with_nothing_to_draw_the_view_says_so_and_still_has_its_options() {
    let _words = crate::l10n::in_english();
    let mut s = state_with(Vec::new());
    let id = charts::add(&mut s.charts, 0, (1, 1), (1, 1, 1, 1)).unwrap();
    s.chart_open = Some(id);
    let said = text_of(&body(&s, &RefAny::new(())).unwrap());
    assert!(said.iter().any(|t| t.starts_with("Select a range with numbers")), "{said:?}");
    assert!(said.iter().any(|t| t == "Colors"));
}

#[test]
fn the_range_is_written_with_a_colon() {
    let _words = crate::l10n::in_english();
    let spec = ChartSpec { first_row: 2, first_column: 1, last_row: 6, last_column: 4, ..ChartSpec::default() };
    assert_eq!(crate::range_text(area_of(&spec)), "A2:D6");
}

#[test]
fn a_phones_chart_takes_the_width_of_the_window_and_a_desktops_the_width_of_its_drawer() {
    let _words = crate::l10n::in_english();
    let mut s = state_with(Vec::new());
    assert_eq!(chart_size(&s), (296.0, 178.0), "a desktop's drawer at its first width, less the padding");
    s.pane_size = 500.0;
    assert_eq!(chart_size(&s), (476.0, 286.0), "a drawer the person widened");
    s.pane_size = 0.0;
    s.phone = true;
    s.window = (383.0, 915.0);
    assert_eq!(chart_size(&s), (359.0, 215.0), "the width less the padding, at the proportions of a wide chart");
    s.window = (100.0, 915.0);
    assert_eq!(chart_size(&s).0, 240.0, "never narrower than a chart can be read");
    s.window = (3000.0, 915.0);
    assert_eq!(chart_size(&s).0, 720.0, "never wider than a chart is worth");
}

#[test]
fn the_first_colour_scheme_is_the_charts_own_and_the_others_have_their_own_swatch() {
    let _words = crate::l10n::in_english();
    let first = swatch_of(0);
    for index in 1..PALETTES {
        assert_ne!(swatch_of(index), first, "scheme {index}");
    }
    assert_eq!(swatch_of(200), swatch_of(PALETTES - 1), "a scheme past the list is the last one");
}

#[test]
fn a_change_of_a_control_and_a_new_chart_are_steps_of_undo_and_the_engine_is_not_asked() {
    let _words = crate::l10n::in_english();
    let mut s = state_with_table();
    let id = open_or_add(&mut s).unwrap();
    apply(&mut s, id, Change::Kind(5));
    assert_eq!(charts::find(&s.charts, id).unwrap().kind, "pie");
    assert!(!s.chart_turn(&crate::worker::Command::Undo));
    assert_eq!(charts::find(&s.charts, id).unwrap().kind, "bar", "the type is back");
    assert!(!s.chart_turn(&crate::worker::Command::Undo));
    assert!(s.charts.is_empty(), "so is the workbook without the chart");
    assert!(!s.chart_turn(&crate::worker::Command::Redo));
    assert_eq!(s.charts.len(), 1);
}

#[test]
fn the_open_chart_takes_a_new_selection_of_numbers_and_a_single_cell_changes_nothing() {
    let _words = crate::l10n::in_english();
    let mut s = state_with_table();
    let id = open_or_add(&mut s).expect("a chart at the active cell");
    crate::show_chart(&mut s, id);
    let select = |s: &mut AppState, from: (i32, i32), to: (i32, i32)| {
        let first = crate::to_cell(crate::engine::CellAddr::new(0, from.0, from.1));
        let last = crate::to_cell(crate::engine::CellAddr::new(0, to.0, to.1));
        s.view.ranges = azul::vec::CellGridRangeVec::from_vec(vec![azul::widgets::CellGridRange { first, last }]);
    };
    select(&mut s, (2, 2), (4, 2));
    crate::follow_selection_with_chart(&mut s);
    let spec = charts::find(&s.charts, id).expect("the chart");
    assert_eq!((spec.first_row, spec.first_column, spec.last_row, spec.last_column), (2, 2, 4, 2));
    select(&mut s, (1, 1), (1, 1));
    crate::follow_selection_with_chart(&mut s);
    let spec = charts::find(&s.charts, id).expect("the chart");
    assert_eq!((spec.first_row, spec.last_row), (2, 4), "one cell changes no chart");
    assert_eq!(s.panel, crate::Panel::Chart, "the drawer stays open");
}

#[test]
fn a_new_chart_is_titled_chart_and_its_number_and_the_title_typed_is_its_own_until_it_is_emptied() {
    let _words = crate::l10n::in_english();
    let mut s = state_with_table();
    let id = open_or_add(&mut s).expect("room for a chart");
    assert_eq!(charts::find(&s.charts, id).unwrap().title, "Chart 1", "the default is written in and saved");
    s.chart_open = Some(id);
    s.chart_title = Some("Revenue".into());
    crate::set_chart_title(&mut s, "  Revenue ");
    let spec = charts::find(&s.charts, id).unwrap().clone();
    assert_eq!((spec.title.as_str(), s.chart_title.clone()), ("Revenue", None));
    assert_eq!(title_of(&s.charts, &spec), "Revenue");
    crate::set_chart_title(&mut s, "");
    let spec = charts::find(&s.charts, id).unwrap().clone();
    assert_eq!(title_of(&s.charts, &spec), "Chart 1", "an empty title is the default again");
}

#[test]
fn the_title_stands_over_the_chart_and_in_the_view_as_a_line_to_edit() {
    let _words = crate::l10n::in_english();
    let mut s = state_with_table();
    let id = open_or_add(&mut s).unwrap();
    s.chart_open = Some(id);
    let said = text_of(&body(&s, &RefAny::new(())).unwrap());
    assert!(said.iter().any(|t| t == "Chart 1"), "{said:?}");
}

#[test]
fn the_drawers_collapse_row_closes_the_chart_as_its_cross_does_and_any_other_panel_too() {
    let _words = crate::l10n::in_english();
    let mut s = state_with_table();
    let id = open_or_add(&mut s).unwrap();
    crate::show_chart(&mut s, id);
    assert_eq!(s.panel, crate::Panel::Chart);
    crate::ui_pane::collapse(&mut s);
    assert_eq!((s.panel, s.chart_open), (crate::Panel::None, None));
    s.panel = crate::Panel::Functions;
    crate::ui_pane::collapse(&mut s);
    assert_eq!(s.panel, crate::Panel::None);
}

#[test]
fn a_phones_drawer_has_the_grip_alone_in_its_header_and_the_title_first_in_its_body() {
    let _words = crate::l10n::in_english();
    let mut s = state_with_table();
    let id = open_or_add(&mut s).unwrap();
    s.chart_open = Some(id);
    assert!(header(&s, &RefAny::new(())).is_some(), "a desktop's header holds the types and the cross");
    s.phone = true;
    assert!(header(&s, &RefAny::new(())).is_none(), "a phone's header bar is the grip's");
    let said = text_of(&body(&s, &RefAny::new(())).expect("the body of the open chart"));
    let first = said.iter().position(|t| t == "Chart 1").expect("the title is in the body");
    let colors = said.iter().position(|t| t == "Colors").expect("the options are in the body");
    assert!(first < colors, "the title comes before the options: {said:?}");
}
