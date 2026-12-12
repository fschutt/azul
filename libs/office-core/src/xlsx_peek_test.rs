use std::io::{Cursor, Write};

use zip::{write::SimpleFileOptions, ZipWriter};

use super::*;

const WORKBOOK: &str = r#"<workbook xmlns:r="x"><bookViews><workbookView activeTab="1"/></bookViews>
<sheets><sheet name="Notes" sheetId="1" r:id="rId1"/><sheet name="Budget" sheetId="2" r:id="rId2"/></sheets></workbook>"#;

const RELS: &str = r#"<Relationships><Relationship Id="rId1" Type="t" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="t" Target="worksheets/sheet2.xml"/></Relationships>"#;

const STYLES: &str = r#"<styleSheet>
<numFmts count="1"><numFmt numFmtId="164" formatCode="0.0&quot;%&quot;"/></numFmts>
<fonts count="3"><font><sz val="11"/><name val="Calibri"/></font><font><b/><sz val="14"/><color rgb="FF336699"/></font><font><i/><u/><strike/></font></fonts>
<fills count="3"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill><fill><patternFill patternType="solid"><fgColor rgb="FFFFFF00"/></patternFill></fill></fills>
<cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0"/></cellStyleXfs>
<cellXfs count="4"><xf numFmtId="0" fontId="0" fillId="0"/><xf numFmtId="164" fontId="1" fillId="2"><alignment horizontal="center" wrapText="1"/></xf><xf numFmtId="9" fontId="2" fillId="0"/><xf numFmtId="14" fontId="0" fillId="0"><alignment horizontal="right"/></xf></cellXfs>
</styleSheet>"#;

const STRINGS: &str = r#"<sst count="4" uniqueCount="4"><si><t>Item</t></si><si><r><t xml:space="preserve">Rent </t></r><r><t>&amp; more</t></r><rPh><t>phonetic</t></rPh></si><si/><si><t>Total</t></si></sst>"#;

const SHEET: &str = r#"<worksheet><dimension ref="A1:D6"/>
<sheetViews><sheetView showGridLines="0"><pane xSplit="1" ySplit="2" topLeftCell="B3" state="frozen"/></sheetView></sheetViews>
<sheetFormatPr defaultRowHeight="15" defaultColWidth="10"/>
<cols><col min="1" max="1" width="20" customWidth="1"/><col min="3" max="4" width="8.43" hidden="1"/></cols>
<sheetData>
<row r="1"><c r="A1" t="s" s="1"><v>0</v></c><c r="B1" t="s"><v>1</v></c><c r="C1" t="s"><v>2</v></c></row>
<row r="2" ht="30" customHeight="1"><c r="A2" s="2"><v>0.25</v></c><c r="B2" s="3"><f>A2*2</f><v>0.5</v></c><c r="D2" t="b"><v>1</v></c></row>
<row r="3" hidden="1"><c r="A3" t="e"><v>#DIV/0!</v></c></row>
<row r="4"><c r="A4" t="inlineStr"><is><t>Inline &amp; text</t></is></c><c r="B4" t="str"><f>"x"&amp;"y"</f><v>xy</v></c><c r="C4" s="1"/></row>
<row r="6"><c r="A6" t="s"><v>3</v></c><c r="B6"><f>SUM(B2:B5)</f></c><c r="C6"><f t="shared" si="0"/><v>7</v></c></row>
</sheetData>
<mergeCells count="1"><mergeCell ref="A1:C1"/></mergeCells></worksheet>"#;

fn book(sheet2: &str) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, text) in [
        ("xl/workbook.xml", WORKBOOK),
        ("xl/_rels/workbook.xml.rels", RELS),
        ("xl/styles.xml", STYLES),
        ("xl/sharedStrings.xml", STRINGS),
        ("xl/worksheets/sheet1.xml", "<worksheet><sheetData/></worksheet>"),
        ("xl/worksheets/sheet2.xml", sheet2),
    ] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn cell(window: &Window, row: u32, column: u32) -> Option<&PeekCell> {
    window.cells.iter().find(|c| c.row == row && c.column == column)
}

#[test]
fn the_saved_tab_is_shown_with_its_values_formulas_and_styles() {
    let peek = Peek::open(&book(SHEET), None).unwrap();
    assert_eq!((peek.shown, peek.info.sheets[peek.shown].name.as_str()), (1, "Budget"));
    let window = peek.window((1, 10), (1, 10));
    assert_eq!(cell(&window, 1, 1).map(|c| (&c.value, c.style)), Some((&PeekValue::Text(String::from("Item")), 1)));
    assert_eq!(cell(&window, 1, 2).map(|c| &c.value), Some(&PeekValue::Text(String::from("Rent & more"))));
    assert_eq!(cell(&window, 2, 1).map(|c| &c.value), Some(&PeekValue::Number(0.25)));
    let b2 = cell(&window, 2, 2).unwrap();
    assert_eq!((b2.value.clone(), b2.formula.as_deref(), b2.style), (PeekValue::Number(0.5), Some("A2*2"), 3));
    assert_eq!(cell(&window, 2, 4).map(|c| &c.value), Some(&PeekValue::Boolean(true)));
    assert_eq!(cell(&window, 3, 1).map(|c| &c.value), Some(&PeekValue::Error(String::from("#DIV/0!"))));
    assert_eq!(cell(&window, 4, 1).map(|c| &c.value), Some(&PeekValue::Text(String::from("Inline & text"))));
    let b4 = cell(&window, 4, 2).unwrap();
    assert_eq!((b4.value.clone(), b4.formula.as_deref()), (PeekValue::Text(String::from("xy")), Some("\"x\"&\"y\"")));
    // an empty cell that only has a style is a cell of the window; an empty shared string is empty text
    assert_eq!(cell(&window, 4, 3).map(|c| (c.value.clone(), c.style)), Some((PeekValue::Empty, 1)));
    assert_eq!(cell(&window, 1, 3).map(|c| &c.value), Some(&PeekValue::Text(String::new())));
    // a formula without a saved value is an empty cell with its formula; a shared formula's follower has no text of its own
    let b6 = cell(&window, 6, 2).unwrap();
    assert_eq!((b6.value.clone(), b6.formula.as_deref()), (PeekValue::Empty, Some("SUM(B2:B5)")));
    let c6 = cell(&window, 6, 3).unwrap();
    assert_eq!((c6.value.clone(), c6.formula.clone()), (PeekValue::Number(7.0), None));
    assert_eq!(window.cells.len(), 13);
}

#[test]
fn the_style_sheet_gives_fonts_fills_alignment_and_number_formats() {
    let peek = Peek::open(&book(SHEET), Some(1)).unwrap();
    assert_eq!(peek.styles.len(), 4);
    let head = &peek.styles[1];
    assert!(head.bold && !head.italic);
    assert_eq!(head.font_size, Some(14.0));
    assert_eq!(head.font_color.as_deref(), Some("#336699"));
    assert_eq!(head.fill.as_deref(), Some("#FFFF00"));
    assert_eq!((head.align, head.wrap), (PeekAlign::Center, true));
    assert_eq!((head.num_fmt_id, head.num_fmt.as_deref()), (164, Some("0.0\"%\"")));
    let thin = &peek.styles[2];
    assert!(thin.italic && thin.underline && thin.strike && !thin.bold);
    assert_eq!((thin.num_fmt_id, thin.num_fmt.clone()), (9, None));
    assert_eq!(peek.styles[3].align, PeekAlign::Right);
    assert_eq!(peek.styles[0], PeekStyle { font_size: Some(11.0), ..PeekStyle::default() });
}

#[test]
fn the_sheets_own_measures_are_read() {
    let peek = Peek::open(&book(SHEET), None).unwrap();
    assert_eq!(peek.frozen, (2, 1));
    assert!(!peek.grid_lines);
    assert_eq!(peek.merges, vec![(1, 1, 1, 3)]);
    assert_eq!(peek.extent, (6, 4));
    assert_eq!(peek.column_px(1), 145.0, "20 characters of 7 px and 5 px of padding");
    assert_eq!(peek.column_px(2), 75.0, "the default column width of 10");
    assert_eq!((peek.column_px(3), peek.column_px(4)), (0.0, 0.0), "hidden columns");
    assert_eq!(peek.default_row_px(), 20.0);
    let window = peek.window((1, 6), (1, 4));
    assert_eq!(window.row_heights, vec![(2, 40.0), (3, 0.0)]);
}

#[test]
fn a_window_holds_only_the_rows_and_columns_it_names() {
    let peek = Peek::open(&book(SHEET), None).unwrap();
    let window = peek.window((4, 6), (2, 3));
    let at: Vec<(u32, u32)> = window.cells.iter().map(|c| (c.row, c.column)).collect();
    assert_eq!(at, vec![(4, 2), (4, 3), (6, 2), (6, 3)]);
    assert_eq!(peek.window((7, 100), (1, 100)), Window::default());
    assert_eq!(peek.window((5, 5), (1, 100)), Window::default(), "a row the sheet does not write is empty");
}

#[test]
fn another_sheet_can_be_asked_for_and_a_missing_one_falls_back() {
    let bytes = book(SHEET);
    let notes = Peek::open(&bytes, Some(0)).unwrap();
    assert_eq!(notes.shown, 0);
    assert_eq!(notes.window((1, 5), (1, 5)), Window::default());
    assert_eq!(Peek::open(&bytes, Some(9)).unwrap().shown, 1);
}

#[test]
fn a_workbook_that_is_no_workbook_is_refused() {
    assert!(matches!(Peek::open(b"not a zip", None), Err(Refusal::NotAZip)));
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("xl/workbook.xml", SimpleFileOptions::default()).unwrap();
    zip.write_all(b"<workbook><sheets><sheet name=\"A\" sheetId=\"1\"/></sheets></workbook>").unwrap();
    let bytes = zip.finish().unwrap().into_inner();
    assert!(matches!(Peek::open(&bytes, None), Err(Refusal::Unreadable(_))), "a sheet with no part");
}

#[test]
fn cut_and_flipped_sheets_never_panic() {
    let whole = book(SHEET);
    for cut in [0usize, 1, 20, 100, 300, 600, whole.len() / 2, whole.len() - 1] {
        let _ = Peek::open(&whole[..cut], None);
    }
    for broken in [&SHEET[..SHEET.len() / 2], &SHEET[..120], "<worksheet><sheetData><row r=\"x\"><c r=\"ZZZZ99\"><v>1", "<sheetData><row><c><f>", "", "<<<>>>"] {
        let Ok(peek) = Peek::open(&book(broken), None) else {
            continue;
        };
        let _ = peek.window((1, 1_000_000), (1, 20_000));
        let _ = peek.column_px(u32::MAX);
    }
}

#[test]
fn a_sheet_of_many_rows_answers_a_deep_window_by_its_row_index() {
    let mut sheet = String::from("<worksheet><sheetData>");
    for row in 1..=20_000u32 {
        sheet.push_str(&format!("<row r=\"{row}\"><c r=\"A{row}\"><v>{row}</v></c><c r=\"B{row}\"><f>A{row}*2</f><v>{}</v></c></row>", row * 2));
    }
    sheet.push_str("</sheetData></worksheet>");
    let peek = Peek::open(&book(&sheet), None).unwrap();
    assert_eq!(peek.extent.0, 20_000);
    let window = peek.window((15_000, 15_002), (1, 2));
    let values: Vec<f64> = window.cells.iter().filter_map(|c| if let PeekValue::Number(n) = c.value { Some(n) } else { None }).collect();
    assert_eq!(values, vec![15_000.0, 30_000.0, 15_001.0, 30_002.0, 15_002.0, 30_004.0]);
}

#[test]
fn cell_references_are_read_in_a1_form() {
    assert_eq!(parse_a1("A1"), Some((1, 1)));
    assert_eq!(parse_a1("$B$7"), Some((2, 7)));
    assert_eq!(parse_a1("AA10"), Some((27, 10)));
    assert_eq!(parse_a1("XFD1048576"), Some((16_384, 1_048_576)));
    assert_eq!(parse_a1("a1"), Some((1, 1)));
    assert_eq!(parse_a1("A0"), None);
    assert_eq!(parse_a1("1A"), None);
    assert_eq!(parse_a1("ABCD1"), None);
    assert_eq!(parse_a1(""), None);
}
