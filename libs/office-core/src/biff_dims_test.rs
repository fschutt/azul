#[cfg(feature = "docx")]
use crate::open::open;
use crate::{
    cfb_map::cfb_map_test::compound,
    package::{Limits, Refusal, STANDARD},
};

use super::*;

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
    assert!(matches!(check_stream(&record14(5, 3, 0, 4), &STANDARD), Err(Refusal::SheetTooBig { .. })));
}

#[test]
fn every_sheet_the_format_has_passes_and_a_sheet_over_the_memory_of_the_limit_is_refused() {
    let largest = record14(0, 65_536, 0, 256);
    assert_eq!(check_stream(&largest, &STANDARD), Ok(()), "65,536 rows by 256 columns is the largest sheet of the format");
    assert!(max_cells(&STANDARD) >= 65_536 * 256, "the standard limit leaves room for it");
    let max = max_cells(&STANDARD);
    // 100,000 rows by 256 columns: 25.6 million cells, over the 22 million the memory of an old workbook holds
    assert_eq!(check_stream(&record14(0, 100_000, 0, 256), &STANDARD), Err(Refusal::SheetTooBig { rows: 100_000, columns: 256, max }));
    // the second sheet of the stream is checked as well
    let mut two = record14(0, 10, 0, 3);
    two.extend(with_head(0x000A, &[]));
    two.extend(record14(0, u32::MAX, 0, 256));
    assert!(matches!(check_stream(&two, &STANDARD), Err(Refusal::SheetTooBig { .. })));
}

#[test]
fn the_cap_follows_the_limit_for_old_workbooks() {
    let claim = record14(0, 65_536, 0, 256);
    let small = Limits { max_legacy_sheet_bytes: 1 << 20, ..STANDARD };
    assert_eq!(max_cells(&small), 1_835_008);
    assert!(matches!(check_stream(&claim, &small), Err(Refusal::SheetTooBig { max: 1_835_008, .. })));
    let large = Limits { max_legacy_sheet_bytes: 64 << 20, ..STANDARD };
    assert_eq!(check_stream(&claim, &large), Ok(()));
    assert_eq!(max_cells(&Limits { max_legacy_sheet_bytes: u64::MAX, ..STANDARD }), u64::MAX / CELL_BYTES, "no overflow");
}

#[test]
fn the_cell_the_reader_reserves_is_the_size_the_cap_counts() {
    assert_eq!(CELL_BYTES, std::mem::size_of::<calamine::Cell<calamine::Data>>() as u64);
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
        let _ = check_xls(&file[..len], &STANDARD);
    }
    for at in (0..file.len().min(2_000)).step_by(3) {
        let mut bent = file.clone();
        bent[at] = 0xFF;
        let _ = check_xls(&bent, &STANDARD);
    }
}

#[test]
fn a_workbook_with_no_stream_of_records_is_left_to_the_reader() {
    assert_eq!(check_xls(&compound(9, &[("Other", &[1, 2, 3])]), &STANDARD), Ok(()));
    assert_eq!(check_xls(b"not a compound file", &STANDARD), Ok(()));
}

#[test]
fn the_workbook_stream_of_excel_5_is_checked_as_well() {
    // BIFF5 calls the stream Book
    let mut old = Vec::new();
    for n in [0u16, 65_535, 0, 65_535, 0] {
        old.extend(n.to_le_bytes());
    }
    let file = compound(9, &[("Book", &with_head(DIMENSIONS, &old))]);
    assert!(matches!(check_xls(&file, &STANDARD), Err(Refusal::SheetTooBig { rows: 65_535, columns: 65_535, .. })));
}
