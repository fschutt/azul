//! The caption's numbers, and the room the charts leave the table.

use azul_appkit::l10n::set_locale;

use super::*;

struct One;

impl ChartSource for One {
    fn shown_rows(&self) -> usize {
        1
    }
    fn text(&self, _row: usize, _column: usize) -> &str {
        "North"
    }
    fn number(&self, _row: usize, _column: usize) -> Option<f64> {
        Some(1_234.5)
    }
    fn column_name(&self, _column: usize) -> &str {
        "Sales"
    }
    fn generation(&self) -> u64 {
        1
    }
}

#[test]
fn the_picks_are_written_like_the_tables_amounts() {
    let _words = crate::l10n::in_english();
    let mut charts = Charts::new(0, 1);
    charts.refresh(&One);
    charts.picked_bar = Some(ChartSelection::create(0, 0, 0.0, 1_234.5));
    assert_eq!(caption(&charts, "Sales"), "North: Sales 1,234.50 in total");
    let _language = set_locale("de-DE");
    assert_eq!(caption(&charts, "Umsatz"), "North: Umsatz 1.234,50 insgesamt");
    let _language = set_locale("en-US");
}

#[test]
fn the_charts_give_way_when_the_table_would_have_no_room() {
    assert!(fits(1280.0, 800.0, 112.0), "the window as it starts");
    assert!(!fits(640.0, 420.0, 112.0), "the smallest window: two charts under each other are taller than it");
}
