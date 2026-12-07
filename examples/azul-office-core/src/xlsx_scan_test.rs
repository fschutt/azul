use std::io::{Cursor, Read, Write};

use zip::{write::SimpleFileOptions, ZipWriter};

use super::*;

/// A reader that gives its bytes a few at a time, as a zip stream may.
struct Trickle<'a> {
    bytes: &'a [u8],
    step: usize,
}

impl Read for Trickle<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.step.min(self.bytes.len()).min(buf.len());
        buf[..n].copy_from_slice(&self.bytes[..n]);
        self.bytes = &self.bytes[n..];
        Ok(n)
    }
}

const SHEET: &str = r#"<worksheet><sheetData>
<row r="1"><c r="A1" t="s"><v>0</v></c><c r="B1"><v>5</v></c><c r="C1" s="3"/></row>
<row r="2"><c r="A2"><f>SUM(B1:B1)</f><v>5</v></c><c r="B2"><f>NOW()</f><v>46000.5</v></c></row>
<row r="40"><c r="A40"><f>VLOOKUP(A1,$D:$E,2,0)</f></c><c r="B40"><f t="shared" ref="B40:B41" si="0">OFFSET(A1,1,1)</f><v>1</v></c><c r="B41"><f t="shared" si="0"/><v>2</v></c>
<c r="C40"><f t="array" ref="C40:C41">{1;2}</f><v>1</v></c></row>
</sheetData></worksheet>"#;

fn counted(xml: &str, step: usize) -> SheetScan {
    scan_sheet(Trickle { bytes: xml.as_bytes(), step }, 1 << 20, &mut || false)
}

#[test]
fn a_sheet_is_counted_whatever_the_chunks() {
    for step in [1, 2, 3, 7, 64, 100_000] {
        let scan = counted(SHEET, step);
        assert_eq!(scan.cells, 9, "step {step}");
        assert_eq!(scan.formulas, 6, "step {step}");
        // every formula but A40 has a saved value
        assert_eq!(scan.cached, 5, "step {step}");
        assert_eq!((scan.array_formulas, scan.shared_formulas), (1, 2), "step {step}");
        assert_eq!(scan.volatile, 2, "NOW and OFFSET, step {step}");
        assert_eq!(scan.whole_line_refs, 1, "$D:$E, step {step}");
        assert_eq!(scan.last_row, 40, "step {step}");
        assert!(!scan.cut);
        assert_eq!(scan.xml_bytes, SHEET.len() as u64);
    }
}

#[test]
fn a_sheet_over_its_cap_or_stopped_is_cut() {
    let scan = scan_sheet(Cursor::new(SHEET.as_bytes()), 100, &mut || false);
    assert!(scan.cut);
    assert_eq!(scan.xml_bytes, 100);
    let mut asked = 0;
    let scan = scan_sheet(Trickle { bytes: SHEET.as_bytes(), step: 50 }, 1 << 20, &mut || {
        asked += 1;
        asked > 3
    });
    assert!(scan.cut);
    assert!(scan.xml_bytes < SHEET.len() as u64);
}

#[test]
fn a_formula_text_that_is_never_closed_does_not_loop_or_panic() {
    let mut xml = String::from("<sheetData><row r=\"1\"><c r=\"A1\"><f>");
    xml.push_str(&"1+".repeat(40_000));
    let scan = counted(&xml, 4096);
    assert_eq!(scan.formulas, 1);
    assert_eq!(scan.volatile, 0);
    let scan = counted("<<<<c<f<v</", 3);
    assert_eq!((scan.cells, scan.formulas), (0, 0));
}

#[test]
fn volatile_functions_are_found_by_name_and_not_inside_strings_or_longer_names() {
    assert!(calls_volatile("IF(A1>1, now(), 0)"));
    assert!(calls_volatile("RANDBETWEEN(1,6)"));
    assert!(calls_volatile("INDIRECT(\"A\"&ROW())"));
    assert!(calls_volatile("TODAY ()"));
    assert!(!calls_volatile("RANDOMIZE(1)"));
    assert!(!calls_volatile("EXCELLENT(1)"));
    assert!(!calls_volatile("MYNOW(1)"));
    assert!(!calls_volatile("A1+NOW"), "a name without a call");
    assert!(!calls_volatile(&without_strings("\"NOW()\"&A1")));
}

#[test]
fn whole_columns_and_rows_are_told_from_cell_ranges() {
    assert!(reads_whole_line("VLOOKUP(A1,$D:$E,2,0)"));
    assert!(reads_whole_line("SUM(Query!A:A)"));
    assert!(reads_whole_line("SUM(3:5)"));
    assert!(reads_whole_line("COUNTIF($B:$B, x)"));
    assert!(!reads_whole_line("SUM(A1:B2)"));
    assert!(!reads_whole_line("SUM(A1:A)"));
    assert!(!reads_whole_line("PRICE:TOTAL"));
    assert!(!reads_whole_line(&without_strings("\"12:30\"")));
    assert!(!reads_whole_line("IF(A1,1,2)"));
}

fn book(sheet: &str, extra: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let mut parts: Vec<(&str, &str)> = vec![
        ("xl/workbook.xml", r#"<workbook xmlns:r="x"><sheets><sheet name="Data" sheetId="1" r:id="rId1"/><sheet name="Gone" sheetId="2" r:id="rId9"/></sheets></workbook>"#),
        ("xl/_rels/workbook.xml.rels", r#"<Relationships><Relationship Id="rId1" Type="t" Target="worksheets/sheet1.xml"/></Relationships>"#),
        ("xl/worksheets/sheet1.xml", sheet),
        ("xl/sharedStrings.xml", r#"<?xml version="1.0"?><sst xmlns="x" count="12" uniqueCount="9"><si><t>a</t></si></sst>"#),
        ("xl/calcChain.xml", "<calcChain/>"),
    ];
    parts.extend_from_slice(extra);
    for (name, text) in parts {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn a_workbook_is_scanned_sheet_by_sheet() {
    let bytes = book(SHEET, &[("xl/externalLinks/externalLink1.xml", "<externalLink/>")]);
    let scan = scan(&bytes).unwrap();
    assert_eq!(scan.sheets.len(), 2);
    assert_eq!(scan.sheets[0].name, "Data");
    assert_eq!(scan.sheets[0].formulas, 6);
    assert_eq!(scan.sheets[1].name, "Gone");
    assert_eq!(scan.sheets[1].cells, 0, "a sheet without a part is empty");
    assert_eq!((scan.cells(), scan.formulas(), scan.uncached()), (9, 6, 1));
    assert_eq!(scan.external_links, 1);
    assert!(scan.has_calc_chain);
    assert_eq!(scan.shared_strings, 9);
    assert!(!scan.is_heavy());
    assert!(!scan.saved_values_are_whole(), "A40 has no saved value and NOW changes");
    assert_eq!(scan.within(&DESKTOP_LIMITS), Ok(()));
}

#[test]
fn a_stopped_scan_marks_the_sheets_it_did_not_reach() {
    let bytes = book(SHEET, &[]);
    let scan = scan_with(&bytes, &mut || true).unwrap();
    assert!(scan.sheets[0].cut);
    assert!(scan.is_heavy(), "a cut scan counts as heavy: nobody knows");
}

#[test]
fn heavy_means_many_cells_many_formulas_or_whole_columns_with_formulas() {
    let sheet = |cells, formulas, whole| SheetScan { cells, formulas, cached: formulas, whole_line_refs: whole, ..SheetScan::default() };
    let scan = |s: SheetScan| Scan { sheets: vec![s], ..Scan::default() };
    assert!(!scan(sheet(100_000, 4_000, 0)).is_heavy());
    assert!(scan(sheet(150_001, 0, 0)).is_heavy());
    assert!(scan(sheet(10, 5_001, 0)).is_heavy());
    assert!(!scan(sheet(10, 100, 100)).is_heavy());
    assert!(scan(sheet(10, 101, 1)).is_heavy());
    assert!(scan(sheet(10, 10, 0)).saved_values_are_whole());
}

#[test]
fn a_workbook_over_the_limits_is_refused_with_its_counts() {
    let scan = Scan { sheets: vec![SheetScan { cells: 7_000_000, formulas: 10, ..SheetScan::default() }], ..Scan::default() };
    assert_eq!(scan.within(&DESKTOP_LIMITS), Err(Refusal::TooManyCells { count: 7_000_000, max: 6_000_000 }));
    assert_eq!(scan.within(&ScanLimits { max_cells: 8_000_000, max_formulas: 5 }), Err(Refusal::TooManyFormulas { count: 10, max: 5 }));
    let refusal = scan.within(&PHONE_LIMITS).unwrap_err();
    assert_eq!(refusal.key(), "kit-office-refuse-cells");
    assert_eq!(refusal.args(), vec![("count", String::from("7000000")), ("max", String::from("1500000"))]);
}

#[test]
fn bytes_that_are_no_workbook_are_refused_not_scanned() {
    assert_eq!(scan(b"not a zip"), Err(Refusal::NotAZip));
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("word/document.xml", SimpleFileOptions::default()).unwrap();
    zip.write_all(b"<x/>").unwrap();
    let bytes = zip.finish().unwrap().into_inner();
    assert!(matches!(scan(&bytes), Err(Refusal::Unreadable(_))));
}

#[test]
fn the_cells_the_ranges_of_a_formula_span_are_added_up() {
    assert_eq!(range_cells("SUM(A1:B2)"), 4);
    assert_eq!(range_cells("SUMPRODUCT((Data!$A$1:$A$20000>13)*(Data!$B$1:$B$20000))"), 40_000);
    assert_eq!(range_cells("SUM(B2:A1)"), 4, "corners in any order");
    assert_eq!(range_cells("VLOOKUP(A1,$D:$E,2,0)"), WHOLE_LINE_CELLS);
    assert_eq!(range_cells("SUM(3:5)"), WHOLE_LINE_CELLS);
    assert_eq!(range_cells("A1+B1"), 0);
    assert_eq!(range_cells("PRICE:TOTAL"), 0);
}

#[test]
fn a_workbook_whose_ranges_add_up_to_much_work_is_heavy_though_it_is_small() {
    // the fixture of the scenarios: 3,000 formulas of two 20,000-cell ranges each, 66,000 cells
    let sheet = SheetScan { cells: 66_000, formulas: 3_000, cached: 3_000, range_cells: 3_000 * 40_000, ..SheetScan::default() };
    assert!(Scan { sheets: vec![sheet], ..Scan::default() }.is_heavy());
    let sheet = SheetScan { cells: 66_000, formulas: 3_000, cached: 3_000, range_cells: 3_000 * 200, ..SheetScan::default() };
    assert!(!Scan { sheets: vec![sheet], ..Scan::default() }.is_heavy());
}

#[test]
fn a_sheet_counts_its_ranges() {
    let scan = counted(SHEET, 64);
    // SUM(B1:B1) is one cell, $D:$E is a whole column, OFFSET(A1,1,1) has no range
    assert_eq!(scan.range_cells, 1 + WHOLE_LINE_CELLS);
}

#[test]
fn a_text_with_one_tag_that_never_closes_is_let_go_and_not_held() {
    let mut xml = String::from("<sheetData><row r=\"1\"><c r=\"A1\"/><c ");
    xml.push_str(&"x".repeat(3 << 20));
    xml.push_str("><v>1</v></c><c r=\"B1\"/></row>");
    let scan = scan_sheet(Trickle { bytes: xml.as_bytes(), step: 200_000 }, 8 << 20, &mut || false);
    assert!(!scan.cut);
    assert_eq!(scan.cells, 2, "A1 and B1: the cell whose tag never closed is let go");
    assert_eq!(scan.xml_bytes, xml.len() as u64);
}
