#[cfg(feature = "docx")]
use crate::open::open;
use crate::{
    cfb_map::cfb_map_test::compound,
    package::{Limits, Refusal, STANDARD},
    sheets_import,
};

use super::*;
use crate::xlsx_patch::Value;

/// The Workbook stream of `forged_dimensions.xls` of calamine's tests (MIT), 1281 bytes: the DIMENSIONS record of its only sheet says the
/// sheet runs from row 0 to row 4,294,967,294 and from column 0 to column 65,534. The reader that believed it asked for 11 petabytes and
/// the program died (calamine 0.38 reserves `rows * columns` cells before it reads one).
static FORGED_STREAM: [&str; 27] = [
    "0908100000060500bb0dcc070000000006000000e1000200b004c10002000000e20000005c0070004e6f6e6520202020",
    "202020202020202020202020202020202020202020202020202020202020202020202020202020202020202020202020",
    "202020202020202020202020202020202020202020202020202020202020202020202020202020202020202020202020",
    "202020202020202042000200b0046101020000003d01020001009c0002000e0019000200000012000200000063000200",
    "0000130002000000af0102000000bc01020000004000020000008d00020000003d001200e0015a00cf3f4e2a38000000",
    "0000010058022200020000000e0002000100b70102000000da000200000031001500c8000000ff7f9001000000000100",
    "0500417269616c31001500c8000000ff7f90010000000001000500417269616c31001500c8000000ff7f900100000000",
    "01000500417269616c31001500c8000000ff7f90010000000001000500417269616c31001500c8000000ff7f90010000",
    "000001000500417269616c31001500c8000000ff7f90010000000001000500417269616c31001500c8000000ff7f9001",
    "0000000001000500417269616c1e040c00a40007000047656e6572616ce00014000600a400f5ff200000f40000000000",
    "000000c020e00014000600a400f5ff200000f40000000000000000c020e00014000600a400f5ff200000f40000000000",
    "000000c020e00014000600a400f5ff200000f40000000000000000c020e00014000600a400f5ff200000f40000000000",
    "000000c020e00014000600a400f5ff200000f40000000000000000c020e00014000600a400f5ff200000f40000000000",
    "000000c020e00014000600a400f5ff200000f40000000000000000c020e00014000600a400f5ff200000f40000000000",
    "000000c020e00014000600a400f5ff200000f40000000000000000c020e00014000600a400f5ff200000f40000000000",
    "000000c020e00014000600a400f5ff200000f40000000000000000c020e00014000600a400f5ff200000f40000000000",
    "000000c020e00014000600a400f5ff200000f40000000000000000c020e00014000600a400f5ff200000f40000000000",
    "000000c020e00014000600a400f5ff200000f40000000000000000c020e00014000600a4000100200000f80000000000",
    "000000c020e00014000700a4000100200000f80000000000000000c02093020400008000ff60010200010085000e00ad",
    "03000000000600536865657431fc00080000000000000000000a0000000908100000061000bb0dcc0700000000060000",
    "000d00020001000c00020064000f000200010011000200000010000800fca9f1d24d62503f5f00020000008000080000",
    "00000001000000250204000000ff0081000200010c00020e0000000000ffffffff0000ffff00002a00020000002b0002",
    "0000008200020001001b00020000001a0002000000140005000200002650150005000200002646830002000100840002",
    "00000026000800333333333333d33f27000800333333333333d33f2800080085eb51b81e85e33f29000800ae47e17a14",
    "aed73fa10022000900640001000100010083002c012c019a9999999999b93f9a9999999999b93f0100120002000000dd",
    "000200000019000200000063000200000013000200000008021000000000000100ff000000000000010f000502080000",
    "000000110001003e021200b602000000004000000000000000000000000a000000",
];

fn from_hex(lines: &[&str]) -> Vec<u8> {
    let text: String = lines.concat();
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("hex")).collect()
}

/// The workbook of the forged file, as a compound file of its own.
pub(crate) fn forged_xls() -> Vec<u8> {
    compound(9, &[("Workbook", &from_hex(&FORGED_STREAM))])
}

// a compound file is opened as an old workbook only where the old formats are read at all
#[test]
#[cfg(feature = "docx")]
fn a_workbook_that_claims_a_sheet_of_petabytes_is_refused_and_nothing_is_allocated() {
    let refusal = open(&forged_xls(), &STANDARD, None).expect_err("forged dimensions");
    assert_eq!(refusal, Refusal::SheetTooBig { rows: 4_294_967_295, columns: 65_535, max: 22_020_096 });
}

/// A workbook stream: the shared texts `texts` (each as the format stores it) and one sheet for each of `sheets` (its records between the
/// beginning and the end).
fn book(texts: &[Vec<u8>], sheets: &[Vec<u8>]) -> Vec<u8> {
    let bof = |kind: u8| with_head(BOF, &[0x00, 0x06, kind, 0, 0xBB, 0x0D, 0xCC, 0x07, 0, 0, 0, 0, 6, 0, 0, 0]);
    let mut out = bof(0x05);
    if !texts.is_empty() {
        let mut data = vec![0u8; 8];
        data.extend(texts.concat());
        out.extend(with_head(SST, &data));
    }
    let named = |at: usize, n: usize| {
        let mut data = u32::try_from(at).expect("small").to_le_bytes().to_vec();
        data.extend([0, 0, 4, 0]);
        data.extend(format!("S{n:03}").bytes());
        with_head(BOUND_SHEET, &data)
    };
    let mut at = out.len() + sheets.len() * named(0, 0).len() + 4;
    let bodies: Vec<Vec<u8>> = sheets.iter().map(|records| [bof(0x10), records.clone(), with_head(EOF, &[])].concat()).collect();
    for (n, body) in bodies.iter().enumerate() {
        out.extend(named(at, n));
        at += body.len();
    }
    out.extend(with_head(EOF, &[]));
    out.extend(bodies.concat());
    out
}

/// A shared text of `len` letters `x`.
fn text(len: u16) -> Vec<u8> {
    let mut out = len.to_le_bytes().to_vec();
    out.push(0);
    out.extend(std::iter::repeat_n(b'x', usize::from(len)));
    out
}

fn number(row: u16, column: u16, value: f64) -> Vec<u8> {
    let mut data = Vec::new();
    data.extend(row.to_le_bytes());
    data.extend(column.to_le_bytes());
    data.extend([0, 0]);
    data.extend(value.to_le_bytes());
    with_head(NUMBER, &data)
}

/// The cell of a shared text.
fn named_text(row: u16, column: u16, which: u32) -> Vec<u8> {
    let mut data = Vec::new();
    data.extend(row.to_le_bytes());
    data.extend(column.to_le_bytes());
    data.extend([0, 0]);
    data.extend(which.to_le_bytes());
    with_head(LABEL_SST, &data)
}

/// What a sheet that says no more than this record is checked as.
fn check_record(record: &[u8], limits: &Limits) -> Result<(), Refusal> {
    check_stream(&book(&[], &[record.to_vec()]), limits)
}

/// What the app makes of a file with this workbook in it.
fn read_book(stream: &[u8]) -> Result<Vec<sheets_import::Sheet>, Refusal> {
    sheets_import::read(&compound(9, &[("Workbook", stream)]))
}

#[test]
fn the_values_and_texts_of_a_workbook_are_read_from_the_copy_that_was_checked() {
    let cells = [record14(0, 2, 0, 3), number(0, 0, 1.5), named_text(1, 2, 1)].concat();
    let sheets = read_book(&book(&[text(3), text(5)], &[cells, number(4, 1, 7.0)])).expect("reads");
    let seen: Vec<(&str, Vec<(u32, u32, Value)>)> = sheets.iter().map(|s| (s.name.as_str(), s.cells.iter().map(|(r, c, cell)| (*r, *c, cell.value.clone())).collect())).collect();
    assert_eq!(seen, vec![("S000", vec![(1, 1, Value::Number(1.5)), (2, 3, Value::Text("xxxxx".into()))]), ("S001", vec![(5, 2, Value::Number(7.0))])]);
}

#[test]
fn two_cells_at_the_two_ends_of_a_sheet_are_refused_before_the_reader_makes_a_place_for_each_between_them() {
    let far = [number(0, 0, 1.0), number(65_535, 65_535, 1.0)].concat();
    assert_eq!(read_book(&book(&[], &[far])), Err(Refusal::SheetTooBig { rows: 65_536, columns: 65_536, max: 22_020_096 }));
    // the two cells that a sheet of the format can have, and a file with two such sheets
    let corners = [number(0, 0, 1.0), number(65_535, 255, 1.0)].concat();
    assert_eq!(check_stream(&book(&[], &[corners.clone()]), &STANDARD), Ok(()));
    assert_eq!(check_stream(&book(&[], &[corners.clone(), corners]), &STANDARD), Err(Refusal::TotalTooLarge { max: 840 << 20 }));
}

#[test]
fn a_sheet_that_claims_too_much_is_found_behind_a_record_that_no_walk_from_the_start_gets_over() {
    // the reader goes to the place of each sheet and never sees the broken record between the start and the first one
    let hidden = book(&[], &[record14(0, u32::MAX, 0, 256)]);
    let gap = [0x34, 0x12, 0xFF, 0xFF, 1, 2, 3];
    let start = hidden.windows(4).position(|w| w == [0x0A, 0, 0, 0]).expect("the end of the start") + 4;
    let mut file = hidden.clone();
    file.splice(start..start, gap);
    let place = hidden.windows(4).position(|w| w == (start as u32).to_le_bytes()).expect("the place of the sheet");
    file[place..place + 4].copy_from_slice(&((start + gap.len()) as u32).to_le_bytes());
    assert_eq!(read_book(&file), Err(Refusal::SheetTooBig { rows: 4_294_967_295, columns: 256, max: 22_020_096 }));
}

#[test]
fn a_sheet_that_begins_behind_the_end_of_the_file_is_a_refusal() {
    let mut file = book(&[], &[number(0, 0, 1.0)]);
    let at = file.windows(2).position(|w| w == BOUND_SHEET.to_le_bytes()).expect("the name of the sheet") + 4;
    file[at..at + 4].copy_from_slice(&0x00FF_FFFFu32.to_le_bytes());
    assert_eq!(read_book(&file), Err(Refusal::Unreadable("a sheet begins behind the end of the file".to_string())));
}

#[test]
fn a_thousand_names_for_one_sheet_are_not_read_a_thousand_times() {
    let mut file = book(&[], &[number(0, 0, 1.0).repeat(100), Vec::new(), Vec::new()]);
    let name = with_head(BOUND_SHEET, &[0; 12]).len();
    let first = file.windows(4).position(|w| w == [0x85, 0, 12, 0]).expect("the first name") + 4;
    let place: Vec<u8> = file[first..first + 4].to_vec();
    for n in 1..3 {
        file[first + n * name..first + n * name + 4].copy_from_slice(&place);
    }
    assert_eq!(check_stream(&file, &STANDARD), Err(Refusal::Unreadable("its sheets lie over each other".to_string())));
}

#[test]
fn a_long_text_named_by_very_many_cells_is_counted_for_each_of_them() {
    let long = 60_000u16;
    // 8,000 cells of 60,000 letters, counted at two bytes a letter: 960 MB from a file of 180 kB
    let cells: Vec<u8> = (0..8_000).flat_map(|row| named_text(row, 0, 0)).collect();
    assert_eq!(read_book(&book(&[text(long)], &[cells])), Err(Refusal::TotalTooLarge { max: 840 << 20 }));
    // a text that is not there is left out, as the reader does it
    let none: Vec<u8> = (0..8_000).flat_map(|row| named_text(row, 0, 9)).collect();
    assert_eq!(check_stream(&book(&[text(long)], &[none]), &STANDARD), Ok(()));
}

#[test]
fn a_shared_text_is_measured_over_the_pieces_it_is_cut_into() {
    // 5 letters: two in the first piece with one byte each, then a piece that says two bytes for each letter; behind it the marks of
    // its look (one, 4 bytes) and 3 more bytes; then a text of its own
    let first = [&[0u8; 8][..], &[5, 0, 0x0C, 1, 0, 3, 0, 0, 0, b'a', b'b']].concat();
    let second = [1u8, b'c', 0, b'd', 0, b'e', 0, 9, 9, 9, 9, 7, 7, 7, 1, 0, 0, b'z'];
    let record = Record { kind: SST, data: &first, more: vec![&second[..]] };
    assert_eq!(text_sizes(&record), Ok(vec![2 * 2 + 3 * 3, 2]));
    let cut = Record { kind: SST, data: &first, more: Vec::new() };
    assert_eq!(text_sizes(&cut), Err(cut_off()));
    // an empty piece in the middle of a text has no first byte that says how wide its letters are
    let empty = Record { kind: SST, data: &first, more: vec![&[][..]] };
    assert_eq!(text_sizes(&empty), Err(cut_off()));
}

#[test]
fn a_record_in_millions_of_empty_pieces_is_refused() {
    let mut stream = with_head(SST, &[0; 8]);
    stream.extend(with_head(CONTINUE, &[]).repeat(MAX_PIECES + 1));
    stream.extend(with_head(EOF, &[]));
    assert_eq!(check_stream(&stream, &STANDARD), Err(Refusal::Unreadable("a record of the workbook is cut into too many pieces".to_string())));
}

#[test]
fn the_cells_of_a_chart_in_a_sheet_are_not_the_sheets() {
    let chart = [with_head(BOF, &[0, 6, 0x20, 0]), number(65_535, 65_535, 1.0), with_head(EOF, &[])].concat();
    let sheet = [number(0, 0, 1.0), chart, number(1, 1, 2.0)].concat();
    assert_eq!(check_stream(&book(&[], &[sheet]), &STANDARD), Ok(()));
}

/// The record of DIMENSIONS of the second generation: first row, last row plus one, first column, last column plus one, 2 bytes of filler.
fn record14(first_row: u32, last_row: u32, first_col: u16, last_col: u16) -> Vec<u8> {
    let mut data = Vec::new();
    data.extend(first_row.to_le_bytes());
    data.extend(last_row.to_le_bytes());
    data.extend(first_col.to_le_bytes());
    data.extend(last_col.to_le_bytes());
    data.extend([0, 0]);
    with_head(DIMENSIONS, &data)
}

fn with_head(kind: u16, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(kind.to_le_bytes());
    out.extend(u16::try_from(data.len()).expect("a record is short").to_le_bytes());
    out.extend(data);
    out
}

#[test]
fn a_claim_is_counted_the_way_the_reader_counts_it() {
    // BIFF5: all four numbers are 16 bits, then two bytes of filler; the last row and column are one past the end
    let mut old = Vec::new();
    for n in [0u16, 100, 0, 5, 0] {
        old.extend(n.to_le_bytes());
    }
    assert_eq!(claim(&old), Some((100, 5)));
    assert_eq!(claim(&record14(0, 100, 0, 5)[4..]), Some((100, 5)));
    assert_eq!(claim(&record14(10, 20, 3, 6)[4..]), Some((10, 3)));
    // the 14-byte form without the filler is the same claim
    assert_eq!(claim(&record14(10, 20, 3, 6)[4..18]), Some((10, 3)));
    // a first column beyond 255 or beyond the last is read as column 0
    assert_eq!(claim(&record14(0, 10, 300, 400)[4..]), Some((10, 400)));
    assert_eq!(claim(&record14(0, 10, 9, 4)[4..]), Some((10, 4)));
    // an empty sheet claims its first cell
    assert_eq!(claim(&record14(7, 0, 2, 0)[4..]), Some((1, 1)));
    // a length the reader refuses anyway
    assert_eq!(claim(&[0; 12]), None);
    assert_eq!(claim(&[]), None);
}

#[test]
fn a_last_row_before_the_first_is_as_large_as_a_claim_can_be() {
    // the reader subtracts without looking: the number wraps round to four billion rows
    let (rows, columns) = claim(&record14(5, 3, 0, 4)[4..]).expect("a claim");
    assert_eq!((rows, columns), (u64::from(u32::MAX - 1), 4));
    assert!(matches!(check_record(&record14(5, 3, 0, 4), &STANDARD), Err(Refusal::SheetTooBig { .. })));
}

#[test]
fn every_sheet_the_format_has_passes_and_a_claim_over_the_memory_of_the_limit_is_refused() {
    let largest = record14(0, 65_536, 0, 256);
    assert_eq!(check_record(&largest, &STANDARD), Ok(()), "65,536 rows by 256 columns is the largest sheet of the format");
    let max = 22_020_096;
    // 100,000 rows by 256 columns: 25.6 million cells, over the 22 million the memory of an old workbook holds
    assert_eq!(check_record(&record14(0, 100_000, 0, 256), &STANDARD), Err(Refusal::SheetTooBig { rows: 100_000, columns: 256, max }));
    // the second sheet is checked as well
    let two = book(&[], &[record14(0, 10, 0, 3), record14(0, u32::MAX, 0, 256)]);
    assert!(matches!(check_stream(&two, &STANDARD), Err(Refusal::SheetTooBig { .. })));
    // the memory for a claim is given back before the next sheet: two hundred full sheets with a cell each are two hundred cells
    let full = vec![[record14(0, 65_536, 0, 256), number(3, 3, 1.0)].concat(); 200];
    assert_eq!(check_stream(&book(&[], &full), &STANDARD), Ok(()));
}

#[test]
fn the_cap_follows_the_limit_for_old_workbooks() {
    let claim = record14(0, 65_536, 0, 256);
    let small = Limits { max_legacy_sheet_bytes: 1 << 20, ..STANDARD };
    assert!(matches!(check_record(&claim, &small), Err(Refusal::SheetTooBig { max: 1_835_008, .. })));
    let large = Limits { max_legacy_sheet_bytes: 64 << 20, ..STANDARD };
    assert_eq!(check_record(&claim, &large), Ok(()));
}

#[test]
fn a_stream_cut_or_bent_anywhere_is_a_result_and_never_a_panic() {
    let stream = from_hex(&FORGED_STREAM);
    for len in 0..stream.len() {
        let _ = check_stream(&stream[..len], &STANDARD);
    }
    for at in (0..stream.len()).step_by(5) {
        for value in [0u8, 0xFF, 0x80, 0x02] {
            let mut bent = stream.clone();
            bent[at] = value;
            let _ = check_stream(&bent, &STANDARD);
        }
    }
    // the compound file around it, cut and bent
    let file = forged_xls();
    for len in (0..file.len()).step_by(41) {
        let _ = checked_xls(&file[..len], &STANDARD);
    }
    for at in (0..file.len().min(2_000)).step_by(3) {
        let mut bent = file.clone();
        bent[at] = 0xFF;
        let _ = checked_xls(&bent, &STANDARD);
    }
}

#[test]
fn a_file_without_a_workbook_we_can_find_is_not_given_to_the_reader() {
    let missing = Err(Refusal::Unreadable("the workbook in it cannot be found".to_string()));
    assert_eq!(checked_xls(&compound(9, &[("Other", &[1, 2, 3])]), &STANDARD), missing);
    assert_eq!(checked_xls(b"not a compound file", &STANDARD), missing);
}

#[test]
fn a_workbook_whose_last_sector_is_cut_short_is_read() {
    let file = compound(9, &[("Workbook", &book(&[text(4_000)], &[number(0, 0, 2.5)]))]);
    // the table of sectors is the last sector here, and its end is the marks of free sectors
    let short = &file[..file.len() - 100];
    let whole = sheets_import::read(&file).expect("reads");
    assert_eq!(whole[0].cells.len(), 1);
    // zeros instead of marks: the sectors behind the last one are none of the workbook's
    assert_eq!(sheets_import::read(short), Ok(whole));
}

#[test]
fn the_workbook_stream_of_excel_5_is_checked_as_well() {
    // BIFF5 calls the stream Book
    let mut old = Vec::new();
    for n in [0u16, 65_535, 0, 65_535, 0] {
        old.extend(n.to_le_bytes());
    }
    let file = compound(9, &[("Book", &book(&[], &[with_head(DIMENSIONS, &old)]))]);
    assert!(matches!(checked_xls(&file, &STANDARD), Err(Refusal::SheetTooBig { rows: 65_535, columns: 65_535, .. })));
}
