//! A table's widths and heights, the border drags and the added rows and columns.

use super::*;
use crate::widgets::rich_text::{
    doc::{RichBlock, RichTableRowVec},
    history::{RichEditGroup, RichTextHistory},
    html,
};

fn doc_with(table: RichTable) -> RichTextDoc {
    RichTextDoc::from_blocks(vec![RichBlock::paragraph("before"), RichBlock::new(RichBlockKind::Table(table), vec![])])
}

fn table_of(doc: &RichTextDoc) -> &RichTable {
    doc.blocks()[1].table().expect("block 1 is a table")
}

fn texts(table: &RichTable) -> Vec<Vec<String>> {
    table
        .rows
        .as_ref()
        .iter()
        .map(|row| row.cells.as_ref().iter().map(|cell| cell.as_str().to_string()).collect())
        .collect()
}

#[test]
fn a_border_moves_the_two_columns_beside_it_and_the_sum_stays() {
    let widths = resized_columns(&[100, 120, 80], 0, 40).expect("room to move");
    assert_eq!(widths, vec![140, 80, 80]);
    assert_eq!(widths.iter().sum::<u32>(), 300);
    let widths = resized_columns(&[100, 120, 80], 1, -30).expect("room to move");
    assert_eq!(widths, vec![100, 90, 110]);
}

#[test]
fn a_column_keeps_its_least_width() {
    // the right column goes down to the least width and no further
    let widths = resized_columns(&[100, 120, 80], 0, 500).expect("moves as far as it can");
    assert_eq!(widths, vec![180, MIN_COLUMN_PX, 80]);
    // the same for the left column
    let widths = resized_columns(&[100, 120, 80], 1, -500).expect("moves as far as it can");
    assert_eq!(widths, vec![100, MIN_COLUMN_PX, 200 - MIN_COLUMN_PX]);
    assert_eq!(widths.iter().sum::<u32>(), 300);
}

#[test]
fn a_border_that_cannot_move_gives_nothing() {
    // no such border, no move, two columns at their least width, a border past the end
    assert_eq!(resized_columns(&[100, 120], 1, 10), None);
    assert_eq!(resized_columns(&[100, 120], 0, 0), None);
    assert_eq!(resized_columns(&[MIN_COLUMN_PX, MIN_COLUMN_PX], 0, 25), None);
    assert_eq!(resized_columns(&[100, 120], usize::MAX, 10), None);
    assert_eq!(resized_columns(&[], 0, 10), None);
    // a drag that asks for more than the table holds stops at the least width
    assert_eq!(resized_columns(&[100, 120], 0, i32::MAX), Some(vec![220 - MIN_COLUMN_PX, MIN_COLUMN_PX]));
    assert_eq!(resized_columns(&[100, 120], 0, i32::MIN), Some(vec![MIN_COLUMN_PX, 220 - MIN_COLUMN_PX]));
}

#[test]
fn a_row_keeps_its_least_and_greatest_height() {
    assert_eq!(resized_row(40, 20), Some(60));
    assert_eq!(resized_row(40, -10), Some(30));
    assert_eq!(resized_row(40, -100), Some(MIN_ROW_PX));
    assert_eq!(resized_row(40, i32::MAX), Some(MAX_EXTENT_PX));
    assert_eq!(resized_row(40, 0), None);
    assert_eq!(resized_row(MIN_ROW_PX, -5), None);
}

#[test]
fn a_pointer_place_that_is_not_a_number_moves_nothing() {
    assert_eq!(whole_px(f32::NAN), 0);
    assert_eq!(whole_px(f32::INFINITY), 0);
    assert_eq!(whole_px(39.6), 40);
    assert_eq!(whole_px(-12.4), -12);
    assert_eq!(whole_px(1.0e12), MAX_EXTENT_PX as i32);
}

#[test]
fn resizing_a_column_of_a_document_sets_every_width() {
    let mut doc = doc_with(RichTable::create_empty(2, 3));
    assert!(table_of(&doc).column_widths_px().is_none(), "a new table is laid out from its text");
    assert!(doc.resize_table_column(1, 0, 40, &[100, 100, 100]));
    assert_eq!(table_of(&doc).column_widths_px(), Some(&[140, 60, 100][..]));
    // the same border again, from the widths the table has
    assert!(doc.resize_table_column(1, 0, -20, &[140, 60, 100]));
    assert_eq!(table_of(&doc).column_widths_px(), Some(&[120, 80, 100][..]));
    // no change, no edit
    assert!(!doc.resize_table_column(1, 0, 0, &[120, 80, 100]));
    // not a table, no such block, widths for another number of columns
    assert!(!doc.resize_table_column(0, 0, 40, &[100, 100, 100]));
    assert!(!doc.resize_table_column(7, 0, 40, &[100, 100, 100]));
    assert!(!doc.resize_table_column(1, 0, 40, &[100, 100]));
}

#[test]
fn resizing_a_row_of_a_document_sets_that_height_only() {
    let mut doc = doc_with(RichTable::create_empty(3, 2));
    assert_eq!(table_of(&doc).row_height_px(1), None);
    assert!(doc.resize_table_row(1, 1, 30, 36));
    assert_eq!(table_of(&doc).row_height_px(0), None);
    assert_eq!(table_of(&doc).row_height_px(1), Some(66));
    assert_eq!(table_of(&doc).row_height_px(2), None);
    assert!(doc.resize_table_row(1, 1, -500, 66));
    assert_eq!(table_of(&doc).row_height_px(1), Some(MIN_ROW_PX));
    assert!(!doc.resize_table_row(1, 3, 10, 30), "no fourth row");
    assert!(!doc.resize_table_row(1, 1, 0, MIN_ROW_PX));
    assert!(!doc.resize_table_row(0, 0, 10, 30), "a paragraph has no rows");
}

#[test]
fn a_row_goes_in_after_the_row_asked_for_and_is_as_wide_as_the_table() {
    let table = RichTable::create(
        RichTableRowVec::from_vec(vec![
            RichTableRow::create(vec![AzString::from("Day"), AzString::from("Plan")].into()),
            RichTableRow::create(vec![AzString::from("Fri"), AzString::from("Drive")].into()),
            RichTableRow::create(vec![AzString::from("Sat"), AzString::from("Canoes")].into()),
        ]),
        true,
    )
    .with_row_heights(&[0, 50, 0]);
    let mut doc = doc_with(table);
    assert!(doc.insert_table_row(1, 1));
    let rows = texts(table_of(&doc));
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[1], ["Fri", "Drive"]);
    assert_eq!(rows[2], ["", ""]);
    assert_eq!(rows[3], ["Sat", "Canoes"]);
    // the heights follow their rows
    assert_eq!(table_of(&doc).row_height_px(1), Some(50));
    assert_eq!(table_of(&doc).row_height_px(2), None);
    assert!(table_of(&doc).has_header);
    // below the last row
    assert!(doc.insert_table_row(1, 3));
    assert_eq!(texts(table_of(&doc)).len(), 5);
    assert!(!doc.insert_table_row(1, 9), "no such row");
    assert!(!doc.insert_table_row(0, 0), "a paragraph has no rows");
}

#[test]
fn a_column_goes_in_after_the_column_asked_for_and_takes_its_width() {
    let table = RichTable::create(
        RichTableRowVec::from_vec(vec![
            RichTableRow::create(vec![AzString::from("A"), AzString::from("B")].into()),
            RichTableRow::create(vec![AzString::from("1"), AzString::from("2")].into()),
        ]),
        false,
    )
    .with_column_widths(&[100, 160]);
    let mut doc = doc_with(table);
    assert!(doc.insert_table_column(1, 0));
    assert_eq!(texts(table_of(&doc)), vec![vec!["A", "", "B"], vec!["1", "", "2"]]);
    assert_eq!(table_of(&doc).column_widths_px(), Some(&[100, 100, 160][..]));
    // after the last column
    assert!(doc.insert_table_column(1, 2));
    assert_eq!(table_of(&doc).columns(), 4);
    assert_eq!(table_of(&doc).column_widths_px(), Some(&[100, 100, 160, 160][..]));
    assert!(!doc.insert_table_column(1, 4), "no such column");
    assert!(!doc.insert_table_column(0, 0), "a paragraph has no columns");
}

#[test]
fn a_column_added_to_a_table_without_widths_leaves_it_without_widths() {
    let mut doc = doc_with(RichTable::create_empty(2, 2));
    assert!(doc.insert_table_column(1, 1));
    assert_eq!(table_of(&doc).columns(), 3);
    assert!(table_of(&doc).column_widths_px().is_none());
}

#[test]
fn a_shorter_row_is_filled_up_before_the_column_goes_in() {
    let table = RichTable::create(
        RichTableRowVec::from_vec(vec![
            RichTableRow::create(vec![AzString::from("a"), AzString::from("b"), AzString::from("c")].into()),
            RichTableRow::create(vec![AzString::from("d")].into()),
        ]),
        false,
    );
    let mut doc = doc_with(table);
    assert!(doc.insert_table_column(1, 1));
    assert_eq!(texts(table_of(&doc)), vec![vec!["a", "b", "", "c"], vec!["d", "", "", ""]]);
}

#[test]
fn widths_that_do_not_match_the_columns_are_not_used() {
    let table = RichTable::create_empty(2, 3).with_column_widths(&[100, 100]);
    assert!(table.column_widths_px().is_none(), "two widths for three columns are dropped");
    let mut table = RichTable::create_empty(2, 3);
    table.column_widths = U32Vec::from_vec(vec![10, 20]);
    assert!(table.column_widths_px().is_none());
}

#[test]
fn a_border_drag_is_one_undo_step() {
    let mut doc = doc_with(RichTable::create_empty(2, 2));
    let mut history = RichTextHistory::create();
    let before = doc.clone();
    assert!(doc.resize_table_column(1, 0, 25, &[100, 100]));
    history.record(&before, RichEditGroup::None);
    let before = doc.clone();
    assert!(doc.insert_table_row(1, 1));
    history.record(&before, RichEditGroup::None);
    assert_eq!(table_of(&doc).rows.as_ref().len(), 3);
    let doc = history.undo(&doc).expect("a step to undo");
    assert_eq!(table_of(&doc).rows.as_ref().len(), 2);
    assert_eq!(table_of(&doc).column_widths_px(), Some(&[125, 75][..]));
    let doc = history.undo(&doc).expect("a step to undo");
    assert!(table_of(&doc).column_widths_px().is_none());
}

#[test]
fn the_widths_and_heights_go_out_in_the_html_of_the_table() {
    let table = RichTable::create_empty(2, 2).with_column_widths(&[120, 80]).with_row_heights(&[0, 48]);
    let out = html::doc_to_html(&doc_with(table));
    assert!(out.contains("<colgroup><col style=\"width: 120px\"><col style=\"width: 80px\"></colgroup>"), "{out}");
    assert!(out.contains("<tr style=\"height: 48px\">"), "{out}");
    // a table without sizes writes none
    let plain = html::doc_to_html(&doc_with(RichTable::create_empty(1, 1)));
    assert!(!plain.contains("colgroup") && !plain.contains("height"), "{plain}");
}
