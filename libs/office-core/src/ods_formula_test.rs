use std::io::{Cursor, Write};

use zip::{write::SimpleFileOptions, CompressionMethod, ZipWriter};

use super::*;

fn same(name: &str) -> String {
    name.to_string()
}

fn convert(raw: &str) -> Option<String> {
    to_excel(raw, &same)
}

#[test]
fn a_reference_loses_its_brackets_and_its_leading_dot() {
    assert_eq!(convert("of:=SUM([.B2:.B3])").as_deref(), Some("SUM(B2:B3)"));
    assert_eq!(convert("of:=[.A1]+[.$B$2]*2").as_deref(), Some("A1+$B$2*2"));
    assert_eq!(convert("of:=SUM([.A:.A])").as_deref(), Some("SUM(A:A)"));
    assert_eq!(convert("of:=SUM([.1:.1])").as_deref(), Some("SUM(1:1)"));
    assert_eq!(convert("of:=SUM([.A1:.B2])").as_deref(), Some("SUM(A1:B2)"));
}

#[test]
fn a_reference_to_another_sheet_has_the_sheet_before_an_exclamation_mark() {
    assert_eq!(convert("of:=[$Sheet2.A1]").as_deref(), Some("Sheet2!A1"));
    assert_eq!(convert("of:=SUM([$Sheet2.A1:.B2])").as_deref(), Some("SUM(Sheet2!A1:B2)"));
    assert_eq!(convert("of:=SUM([Sheet2.A1:Sheet2.B2])").as_deref(), Some("SUM(Sheet2!A1:B2)"));
    assert_eq!(convert("of:=['My sheet'.A1]").as_deref(), Some("'My sheet'!A1"));
    assert_eq!(convert("of:=[$'It''s'.$A$1]").as_deref(), Some("'It''s'!$A$1"));
    // a name that is a cell, or has a character a plain name has not, is quoted
    assert_eq!(convert("of:=[$A1.B1]").as_deref(), Some("'A1'!B1"));
    assert_eq!(convert("of:=[$Q3.B1]").as_deref(), Some("'Q3'!B1"));
    assert_eq!(convert("of:=[$Q-3.B1]").as_deref(), Some("'Q-3'!B1"));
    assert_eq!(convert("of:=[$Totals.B1]").as_deref(), Some("Totals!B1"));
}

#[test]
fn a_sheet_has_the_name_it_was_given_in_the_package() {
    let renamed = |name: &str| if name == "Q1/Q2" { "Q1 Q2".to_string() } else { name.to_string() };
    assert_eq!(to_excel("of:=[$'Q1/Q2'.A1]", &renamed).as_deref(), Some("'Q1 Q2'!A1"));
    assert_eq!(to_excel("of:=[$'Q1/Q2'.A1:.A3]", &renamed).as_deref(), Some("'Q1 Q2'!A1:A3"));
}

#[test]
fn a_separator_is_a_comma_and_an_array_has_its_rows_between_semicolons() {
    assert_eq!(convert("of:=IF([.A1]>0;\"yes\";\"no\")").as_deref(), Some("IF(A1>0,\"yes\",\"no\")"));
    assert_eq!(convert("of:=SUM({1;2|3;4})").as_deref(), Some("SUM({1,2;3,4})"));
    // a text is copied as it is, with its semicolons, brackets and doubled quotes
    assert_eq!(convert("of:=\"a;b [.A1] \"\"q\"\"\"&[.B1]").as_deref(), Some("\"a;b [.A1] \"\"q\"\"\"&B1"));
}

#[test]
fn a_function_of_the_old_namespace_has_its_plain_name() {
    assert_eq!(convert("of:=COM.MICROSOFT.NORM.S.DIST([.A1];1)").as_deref(), Some("NORM.S.DIST(A1,1)"));
    assert_eq!(convert("of:=SUM(1.5E3;[.A1])").as_deref(), Some("SUM(1.5E3,A1)"));
}

#[test]
fn a_formula_of_another_kind_of_file_is_only_without_its_equal_sign() {
    assert_eq!(convert("=SUM(A1:B2)").as_deref(), Some("SUM(A1:B2)"));
    assert_eq!(convert("SUM(A1:B2)").as_deref(), Some("SUM(A1:B2)"));
    assert_eq!(convert("msoxl:=SUM(A1:B2)").as_deref(), Some("SUM(A1:B2)"));
}

#[test]
fn a_reference_that_has_no_form_in_the_new_file_leaves_the_formula_out() {
    assert_eq!(convert("of:=[.A1]~[.B2]"), None, "a union");
    assert_eq!(convert("of:=[.A1:.B2]![.B1:.C3]"), None, "an intersection");
    assert_eq!(convert("of:=SUM([$Sheet1.A1:$Sheet3.A1])"), None, "a range over several sheets");
    assert_eq!(convert("of:=SUM([.A1"), None, "an open bracket");
    assert_eq!(convert("of:=\"open"), None, "an open text");
    assert_eq!(convert("of:="), None);
    assert_eq!(convert("of:=[.A1:.B2:.C3]"), None);
}

#[test]
fn a_reference_that_was_deleted_is_a_reference_error() {
    assert_eq!(convert("of:=[.#REF!]+1").as_deref(), Some("#REF!+1"));
    assert_eq!(convert("of:=SUM([$Sheet1.#REF!:.#REF!])").as_deref(), Some("SUM(#REF!)"));
}

/// An `.ods` file with two sheets, the second named with a `/`; its cells hold values and formulas.
fn ods() -> Vec<u8> {
    let ns = concat!(
        r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" "#,
        r#"xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" "#,
        r#"xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0""#,
    );
    let cell = |value: f64, formula: &str| format!(r#"<table:table-cell table:formula="{formula}" office:value-type="float" office:value="{value}"><text:p>{value}</text:p></table:table-cell>"#);
    let number = |value: f64| format!(r#"<table:table-cell office:value-type="float" office:value="{value}"><text:p>{value}</text:p></table:table-cell>"#);
    let content = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><office:document-content {ns} office:version="1.2"><office:body><office:spreadsheet>
        <table:table table:name="Q1/Q2"><table:table-row>{}{}</table:table-row><table:table-row>{}</table:table-row></table:table>
        <table:table table:name="Totals"><table:table-row>{}</table:table-row></table:table>
        </office:spreadsheet></office:body></office:document-content>"#,
        number(5.0),
        number(7.0),
        cell(12.0, "of:=SUM([.A1:.B1])"),
        cell(24.0, "of:=[$'Q1/Q2'.A2]*2"),
    );
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("mimetype", SimpleFileOptions::default().compression_method(CompressionMethod::Stored)).unwrap();
    zip.write_all(b"application/vnd.oasis.opendocument.spreadsheet").unwrap();
    zip.start_file("META-INF/manifest.xml", SimpleFileOptions::default()).unwrap();
    zip.write_all(br#"<?xml version="1.0" encoding="UTF-8"?><manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.2"><manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.spreadsheet"/></manifest:manifest>"#).unwrap();
    zip.start_file("content.xml", SimpleFileOptions::default()).unwrap();
    zip.write_all(content.as_bytes()).unwrap();
    zip.finish().unwrap().into_inner()
}

#[test]
fn the_cells_of_an_opendocument_spreadsheet_have_formulas_the_package_can_hold() {
    let sheets = crate::sheets_import::read(&ods()).expect("reads");
    let formulas: Vec<Vec<Option<&str>>> = sheets.iter().map(|s| s.cells.iter().map(|(_, _, c)| c.formula.as_deref()).collect()).collect();
    assert_eq!(formulas, vec![vec![None, None, Some("SUM(A1:B1)")], vec![Some("'Q1 Q2'!A2*2")]]);
    // the package names the first sheet the way the formula of the second does
    let package = crate::sheets_import::package(&sheets).expect("package");
    let book = crate::package::read_part(&package, "xl/workbook.xml", 1 << 20).expect("workbook part");
    assert!(String::from_utf8_lossy(&book).contains(r#"name="Q1 Q2""#));
    let second = crate::package::read_part(&package, "xl/worksheets/sheet2.xml", 1 << 20).expect("sheet part");
    assert!(String::from_utf8_lossy(&second).contains("<f>'Q1 Q2'!A2*2</f>"), "{}", String::from_utf8_lossy(&second));
}
