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

/// One record of an `.xlsb`: its type and its length in the short form of the format, and its data.
fn bin(kind: u16, data: &[u8]) -> Vec<u8> {
    let mut out = if kind < 0x80 { vec![kind as u8] } else { vec![(kind & 0x7F) as u8 | 0x80, (kind >> 7) as u8] };
    assert!(data.len() < 0x80, "one byte of length is enough here");
    out.push(data.len() as u8);
    out.extend_from_slice(data);
    out
}

fn wide(text: &str) -> Vec<u8> {
    let units: Vec<u16> = text.encode_utf16().collect();
    (units.len() as u32).to_le_bytes().into_iter().chain(units.iter().flat_map(|u| u.to_le_bytes())).collect()
}

/// An `.xlsb` with one sheet: its shared texts, and its cells as row, column, type and data.
fn xlsb(texts: &[&str], cells: &[(u32, u32, u16, &[u8])]) -> Vec<u8> {
    let mut book = bin(0x009C, &[&[0u8; 8][..], &wide("rId1"), &wide("Data")].concat());
    book.extend(bin(0x0090, &[]));
    book.extend(bin(0x009D, &[]));
    let mut shared = bin(0x009F, &[(texts.len() as u32).to_le_bytes(), (texts.len() as u32).to_le_bytes()].concat());
    for text in texts {
        shared.extend(bin(0x0013, &[&[0u8][..], &wide(text)].concat()));
    }
    let mut sheet = [bin(0x0094, &[0; 16]), bin(0x0091, &[])].concat();
    for (row, column, kind, data) in cells {
        sheet.extend(bin(0x0000, &row.to_le_bytes()));
        sheet.extend(bin(*kind, &[&column.to_le_bytes()[..], &[0; 4], data].concat()));
    }
    sheet.extend(bin(0x0092, &[]));
    let rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Target="worksheets/sheet1.bin"/></Relationships>"#;
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in [("xl/workbook.bin", &book[..]), ("xl/_rels/workbook.bin.rels", rels), ("xl/sharedStrings.bin", &shared), ("xl/worksheets/sheet1.bin", &sheet)] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

const REAL: u16 = 0x0005;
const SHARED: u16 = 0x0007;

#[test]
fn a_binary_workbook_is_read_cell_by_cell_wherever_the_cells_are() {
    let number = 1.5f64.to_le_bytes();
    // the first and the last cell a sheet can have: as a rectangle seventeen billion places
    let file = xlsb(&["north", "south"], &[(0, 0, REAL, &number), (1, 2, SHARED, &[1, 0, 0, 0]), (1_048_575, 16_383, REAL, &number)]);
    let sheets = read(&file).expect("reads");
    assert_eq!(sheets.len(), 1);
    assert_eq!(sheets[0].name, "Data");
    assert_eq!(
        sheets[0].cells,
        vec![(1, 1, cell(Value::Number(1.5), None, None)), (2, 3, cell(Value::Text("south".into()), None, None)), (1_048_576, 16_384, cell(Value::Number(1.5), None, None))]
    );
    let opened = open(&file, &STANDARD, None).expect("opens");
    assert_eq!((opened.family, opened.origin), (Family::Excel, crate::open::Origin::Legacy));
}

#[test]
fn a_cell_in_a_column_no_sheet_has_is_refused() {
    let number = 1.5f64.to_le_bytes();
    let file = xlsb(&[], &[(0, 0, REAL, &number), (0, u32::MAX, REAL, &number)]);
    assert_eq!(read(&file), Err(Refusal::Unreadable("a cell lies outside of its sheet".to_string())));
}

#[test]
fn a_cell_that_names_a_text_the_file_does_not_have_is_a_refusal_and_not_the_end_of_the_program() {
    let file = xlsb(&["a", "b", "c"], &[(0, 0, SHARED, &[5, 0, 0, 0])]);
    assert_eq!(read(&file), Err(Refusal::Unreadable(crate::foreign::STOPPED.to_string())));
}

#[test]
fn a_shared_text_that_every_cell_names_is_counted_for_each() {
    let cells: Vec<(u32, u32, u16, &[u8])> = (0..100).map(|row| (row, 0, SHARED, &[0, 0, 0, 0][..])).collect();
    let file = xlsb(&["fifty letters, written once and named a hundred ti"], &cells);
    assert_eq!(read(&file).expect("reads")[0].cells.len(), 100);
    // room for the hundred cells and a little more, and none for a hundred copies of the text
    let cells = 100 * std::mem::size_of::<(u32, u32, Cell)>() as u64;
    let small = Limits { max_legacy_sheet_bytes: cells / MEMORY_PER_FILE_BYTE + 10, ..STANDARD };
    assert!(matches!(sheets_of_xlsb(file, Room::new(&small)), Err(Refusal::TotalTooLarge { .. })));
}

#[test]
fn a_workbook_with_more_cells_than_the_app_takes_is_refused_and_not_cut() {
    let mut count = Count(MAX_CELLS - 1);
    assert_eq!(count.one(), Ok(()));
    assert_eq!(count.one(), Err(Refusal::TooManyCells { count: 5_000_001, max: 5_000_000 }));
}
