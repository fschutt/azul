//! The chart pane: its types, the default, and that the pane says what is missing before it draws and says why Insert is disabled.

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

#[test]
fn the_pane_offers_every_type_of_the_chart_widget_once_and_starts_on_columns() {
    let kinds: Vec<ChartKind> = KINDS.iter().map(|(kind, _)| *kind).collect();
    for (i, a) in kinds.iter().enumerate() {
        assert!(!kinds[i + 1..].contains(a), "{a:?} is offered twice");
    }
    assert_eq!(kinds.len(), 7);
    assert_eq!(ChartDraft::default().chart_kind(), ChartKind::Bar);
    assert_eq!(ChartDraft { kind: 99 }.chart_kind(), ChartKind::Donut, "a choice past the list is the last one");
    for (_, key) in &KINDS {
        assert!(key.starts_with("azsheets-chart-kind-"));
    }
}

#[test]
fn with_nothing_to_draw_the_pane_says_so_and_still_shows_the_disabled_insert_with_its_reason() {
    let _words = crate::l10n::in_english();
    let s = state_with(Vec::new());
    let mut said = Vec::new();
    texts(&content(&s, &RefAny::new(())), &mut said);
    assert!(said.iter().any(|t| t.starts_with("Select a range with numbers")), "{said:?}");
    assert!(said.iter().any(|t| t == "Insert"), "{said:?}");
    assert!(said.iter().any(|t| t == "Export as PDF"), "the export stands there too, disabled: {said:?}");
}

#[test]
fn with_numbers_selected_the_pane_draws_a_preview_and_not_the_missing_range_sentence() {
    let _words = crate::l10n::in_english();
    let mut s = state_with(vec![number(1, 1, "1"), number(2, 1, "2"), number(3, 1, "3")]);
    s.view.ranges = azul::vec::CellGridRangeVec::from_vec(vec![crate::to_range(crate::engine::CellArea::spanning(0, 1, 1, 3, 1))]);
    let dom = content(&s, &RefAny::new(()));
    let mut said = Vec::new();
    texts(&dom, &mut said);
    assert!(!said.iter().any(|t| t.starts_with("Select a range with numbers")), "{said:?}");
    assert!(said.iter().any(|t| t.starts_with("Data: A1 - A3")), "{said:?}");
}

#[test]
fn a_phones_preview_takes_the_width_beside_the_rail_and_a_desktops_keeps_its_size() {
    let _words = crate::l10n::in_english();
    let mut s = state_with(Vec::new());
    assert_eq!(preview_size(&s), (PREVIEW_WIDTH, PREVIEW_HEIGHT), "a desktop");
    s.phone = true;
    s.window = (383.0, 915.0);
    assert_eq!(preview_size(&s), (367.0, 220.0), "the width less the pane's padding, at the proportions of a wide chart");
    s.window = (100.0, 915.0);
    assert_eq!(preview_size(&s).0, 240.0, "never narrower than a chart can be read");
    s.window = (3000.0, 915.0);
    assert_eq!(preview_size(&s).0, 520.0, "never wider than the pane is worth");
}
