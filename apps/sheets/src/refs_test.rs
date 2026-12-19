//! The references of a formula as the card under the band lists them.

use super::*;

#[test]
fn a_formula_lists_its_cells_and_ranges_in_order_with_their_places() {
    let refs = formula_references("=SUM($B$3:B12)*A1+Sheet2!C3");
    let said: Vec<(&str, (i32, i32), (i32, i32), bool)> = refs.iter().map(|r| (r.address.as_str(), r.first, r.last, r.other_sheet)).collect();
    assert_eq!(
        said,
        vec![("B3:B12", (3, 2), (12, 2), false), ("A1", (1, 1), (1, 1), false), ("C3", (3, 3), (3, 3), true)]
    );
    assert_eq!((refs[0].start, refs[0].end), (5, 13), "the characters of $B$3:B12");
}

#[test]
fn a_range_written_backwards_has_its_corners_the_right_way_round() {
    let refs = formula_references("=C5:A2");
    assert_eq!((refs[0].first, refs[0].last), ((2, 1), (5, 3)));
    assert_eq!(refs[0].address, "C5:A2", "the address stays as written");
}

#[test]
fn a_function_a_string_a_text_and_a_cell_off_the_sheet_have_no_reference() {
    assert!(formula_references("=LOG10(5)+\"A1\"").is_empty());
    assert!(formula_references("A1+B2").is_empty(), "no formula");
    assert!(formula_references("=A1048577").is_empty(), "a row past the last");
    assert!(formula_references("=ZZZ1").is_empty(), "a column past the last");
}

#[test]
fn a_column_is_numbered_like_the_letters_say() {
    assert_eq!(column_number("A"), Some(1));
    assert_eq!(column_number("z"), Some(26));
    assert_eq!(column_number("AA"), Some(27));
    assert_eq!(column_number("XFD"), Some(16_384));
}
