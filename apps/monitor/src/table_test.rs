//! The process table spans its pane: the last column takes the room the others leave.

use super::*;

fn sum(cols: &[DataTableColumn]) -> f32 {
    cols.iter().map(|c| c.width).sum()
}

#[test]
fn in_a_wide_pane_the_last_column_takes_the_room_the_others_leave() {
    let _words = crate::l10n::in_english();
    let cols = columns_at(1280.0);
    assert!((sum(&cols) - (1280.0 - SCROLLBAR_PX)).abs() < 0.5, "{}", sum(&cols));
    let plain = columns();
    for (a, b) in cols.iter().zip(&plain).take(cols.len() - 1) {
        assert!((a.width - b.width).abs() < f32::EPSILON, "{}", a.title.as_str());
    }
}

#[test]
fn in_a_narrow_pane_every_column_keeps_its_own_width() {
    let _words = crate::l10n::in_english();
    let cols = columns_at(400.0);
    assert!((sum(&cols) - sum(&columns())).abs() < f32::EPSILON);
}
