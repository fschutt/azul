use super::*;
use crate::{
    open::{open, Family},
    package::{read_part, STANDARD},
};

fn cell(value: Value, formula: Option<&str>, style: Option<u32>) -> Cell {
    Cell { value, formula: formula.map(str::to_string), style }
}

fn sample() -> Vec<Sheet> {
    vec![
        Sheet {
            name: "Q3 & plans".to_string(),
            cells: vec![
                (2, 1, cell(Value::Text("south".into()), None, None)),
                (1, 1, cell(Value::Text("region".into()), None, None)),
                (1, 2, cell(Value::Number(42.5), None, None)),
                (2, 2, cell(Value::Number(43_831.0), None, Some(DATE_STYLE))),
                (3, 2, cell(Value::Number(85.0), Some("=B1*2"), None)),
                (3, 3, cell(Value::Bool(true), None, None)),
                (4, 1, cell(Value::Error("#DIV/0!".into()), Some("1/0"), None)),
            ],
        },
        Sheet { name: "a:b/c?d*e[f]g-0123456789-0123456789-0123456789".to_string(), cells: Vec::new() },
        Sheet { name: "q3 & PLANS".to_string(), cells: Vec::new() },
    ]
}

fn text_of(file: &[u8], part: &str) -> String {
    String::from_utf8(read_part(file, part, 1 << 20).unwrap()).unwrap()
}

#[test]
fn what_calamine_reads_is_written_as_a_package_the_apps_open() {
    let file = package(&sample()).unwrap();
    let opened = open(&file, &STANDARD, None).unwrap();
    assert_eq!(opened.family, Family::Excel);
    for part in ["[Content_Types].xml", "_rels/.rels", "xl/workbook.xml", "xl/_rels/workbook.xml.rels", "xl/styles.xml", "xl/worksheets/sheet1.xml", "xl/worksheets/sheet2.xml", "xl/worksheets/sheet3.xml"] {
        roxmltree::Document::parse(&text_of(&file, part)).unwrap_or_else(|e| panic!("{part}: {e}"));
    }
    let sheet = text_of(&file, "xl/worksheets/sheet1.xml");
    assert!(sheet.contains("<row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t>region</t></is></c><c r=\"B1\"><v>42.5</v></c></row>"), "{sheet}");
    assert!(sheet.contains("<c r=\"B2\" s=\"1\"><v>43831</v></c>"), "a date has the date format: {sheet}");
    assert!(sheet.contains("<c r=\"B3\"><f>B1*2</f><v>85</v></c>"), "{sheet}");
    assert!(sheet.contains("<c r=\"C3\" t=\"b\"><v>1</v></c>"), "{sheet}");
    assert!(sheet.contains("<c r=\"A4\" t=\"e\"><f>1/0</f><v>#DIV/0!</v></c>"), "{sheet}");
    assert!(sheet.find("r=\"A1\"").unwrap() < sheet.find("r=\"A2\"").unwrap(), "rows are in order");
}

#[test]
fn sheet_names_are_ones_excel_accepts_and_different() {
    let file = package(&sample()).unwrap();
    let book = text_of(&file, "xl/workbook.xml");
    assert!(book.contains("name=\"Q3 &amp; plans\""), "{book}");
    assert!(book.contains("name=\"a b c d e f g-0123456789-012345\""), "no :\\/?*[] and at most 31 characters: {book}");
    assert!(book.contains("name=\"q3 &amp; PLANS (2)\""), "a name that is taken gets a number: {book}");
}

#[test]
fn a_file_that_is_no_spreadsheet_is_a_sentence_not_a_panic() {
    assert!(matches!(to_xlsx(b"not a spreadsheet at all"), Err(Refusal::Unreadable(_))));
    assert!(matches!(to_xlsx(&[]), Err(Refusal::Unreadable(_))));
    let mut cut = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    cut.resize(600, 0);
    assert!(to_xlsx(&cut).is_err());
}

#[test]
fn a_sheet_that_would_be_too_large_is_refused_and_not_cut() {
    let cells = (1..=200u32).map(|r| (r, 1, cell(Value::Text("x".repeat(100)), None, None))).collect();
    let sheets = vec![Sheet { name: "Big".to_string(), cells }];
    assert!(package_within(&sheets, 1 << 20).is_ok());
    let refused = package_within(&sheets, 5_000).unwrap_err();
    assert!(matches!(&refused, Refusal::Unreadable(why) if why.contains("\"Big\"")), "{refused:?}");
}
