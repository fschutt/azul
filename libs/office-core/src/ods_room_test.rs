use super::*;
use crate::package::{Limits, STANDARD};

fn table(rows: &str) -> String {
    format!("<office:document-content><office:body><office:spreadsheet>{}</office:spreadsheet></office:body></office:document-content>", sheet(rows))
}

fn sheet(rows: &str) -> String {
    format!("<table:table table:name=\"T\"><table:table-column/>{rows}</table:table>")
}

fn checked(xml: &str) -> Result<(), Refusal> {
    check(xml, &mut Room::new(&STANDARD))
}

const TOO_MUCH: Result<(), Refusal> = Err(Refusal::TotalTooLarge { max: 840 << 20 });

#[test]
fn the_empty_rows_and_cells_that_fill_every_sheet_count_nothing() {
    // what LibreOffice writes behind the last cell of a sheet
    let cell = r#"<table:table-cell office:value-type="float" office:value="1"><text:p>1</text:p></table:table-cell>"#;
    let rest = r#"<table:table-cell table:number-columns-repeated="16383"/>"#;
    let rows = format!(r#"<table:table-row>{cell}{rest}</table:table-row><table:table-row table:number-rows-repeated="1048575"><table:table-cell table:number-columns-repeated="16384"/></table:table-row>"#);
    let tiny = Limits { max_legacy_sheet_bytes: 2, ..STANDARD };
    assert_eq!(check(&table(&rows), &mut Room::new(&tiny)), Ok(()), "one cell has room in 140 bytes");
}

#[test]
fn a_row_repeated_to_the_end_of_the_sheet_is_refused() {
    let cell = r#"<table:table-cell table:number-columns-repeated="100" office:value-type="float" office:value="1"/>"#;
    let rows = format!(r#"<table:table-row table:number-rows-repeated="1048576">{cell}</table:table-row>"#);
    assert_eq!(checked(&table(&rows)), Err(Refusal::SheetTooBig { rows: 1_048_576, columns: 100, max: 22_020_096 }));
}

#[test]
fn two_cells_far_apart_are_refused() {
    let cell = r#"<table:table-cell office:value-type="float" office:value="1"/>"#;
    let rows = format!(
        r#"<table:table-row>{cell}</table:table-row><table:table-row table:number-rows-repeated="1000000"/><table:table-row><table:table-cell table:number-columns-repeated="9999"/>{cell}</table:table-row>"#
    );
    assert_eq!(checked(&table(&rows)), Err(Refusal::SheetTooBig { rows: 1_000_002, columns: 10_000, max: 22_020_096 }));
}

#[test]
fn many_sheets_that_each_have_room_have_none_together() {
    let cell = r#"<table:table-cell table:number-columns-repeated="1000" office:value-type="float" office:value="1"/>"#;
    let one = sheet(&format!(r#"<table:table-row table:number-rows-repeated="10000">{cell}</table:table-row>"#));
    assert_eq!(checked(&one), Ok(()));
    assert_eq!(checked(&one.repeat(3)), TOO_MUCH);
}

#[test]
fn a_text_is_counted_for_every_cell_it_is_written_into() {
    let long = "x".repeat(60_000);
    let in_value = format!(r#"<table:table-cell table:number-columns-repeated="16384" office:value-type="string" office:string-value="{long}"/>"#);
    let in_text = format!(r#"<table:table-cell table:number-columns-repeated="16384" office:value-type="string"><text:p>{long}</text:p></table:table-cell>"#);
    let in_formula = format!(r#"<table:table-cell table:number-columns-repeated="16384" table:formula="of:=&quot;{long}&quot;"/>"#);
    for cell in [in_value, in_text, in_formula] {
        assert_eq!(checked(&table(&format!("<table:table-row>{cell}</table:table-row>"))), TOO_MUCH, "{}", &cell[..140]);
    }
    // a count of spaces instead of the spaces
    let spaces = r#"<table:table-row><table:table-cell office:value-type="string"><text:p>a<text:s text:c="4000000000"/>b</text:p></table:table-cell></table:table-row>"#;
    assert_eq!(checked(&table(spaces)), TOO_MUCH);
}

#[test]
fn many_rows_with_their_only_cell_at_the_far_end_are_counted_from_the_first_column() {
    // the rectangle is one column wide, but the reader keeps every row from its first column on
    let row = r#"<table:table-row><table:table-cell table:number-columns-repeated="16383"/><table:table-cell office:value-type="float" office:value="1"/></table:table-row>"#;
    assert_eq!(checked(&table(&row.repeat(100))), Ok(()));
    assert_eq!(checked(&table(&row.repeat(1_000))), TOO_MUCH);
}

#[test]
fn a_table_inside_a_cell_ends_neither_the_row_nor_the_sheet() {
    let cell = r#"<table:table-cell office:value-type="float" office:value="1"/>"#;
    let inner = format!(r#"<table:table-cell office:value-type="float" office:value="2"><table:table><table:table-row>{cell}</table:table-row></table:table></table:table-cell>"#);
    let rows = format!(
        r#"<table:table-row>{inner}<table:table-cell table:number-columns-repeated="9998"/>{cell}</table:table-row><table:table-row table:number-rows-repeated="1000000">{cell}</table:table-row>"#
    );
    assert_eq!(checked(&table(&rows)), Err(Refusal::SheetTooBig { rows: 1_000_001, columns: 10_000, max: 22_020_096 }));
}
