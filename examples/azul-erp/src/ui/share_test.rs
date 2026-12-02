//! Files going out and coming in.

use super::*;
use crate::fixtures_test::empty_erp;

#[test]
fn a_csv_that_comes_in_opens_the_import_page_with_its_preview() {
    let mut s = empty_erp();
    open_in(
        &mut s,
        "new.csv",
        b"Name;Category;Date;Cost;Life\nDrill press;Tools;01.03.2026;2.400,00;8\n",
    );
    assert_eq!(s.state.page, "/assets/import");
    let draft = s.state.import.as_ref().expect("the import's draft");
    assert_eq!(draft.name, "new.csv");
    assert!(!draft.table.rows.is_empty(), "the rows were read");
}

#[test]
fn bytes_that_are_not_a_csv_say_so_and_start_nothing() {
    let mut s = empty_erp();
    open_in(&mut s, "empty.csv", b"");
    assert!(s.state.import.is_none());
    assert!(s.state.notice.starts_with("empty.csv:"), "{}", s.state.notice);
}

#[test]
fn text_that_is_not_utf8_is_read_with_replacement_characters_never_a_crash() {
    let mut s = empty_erp();
    let mut bytes = b"Name;Cost\nPress \xFF;10,00\n".to_vec();
    bytes.push(b'\n');
    open_in(&mut s, "latin.csv", &bytes);
    let draft = s.state.import.as_ref().expect("the draft: the rows were read");
    assert!(draft.table.rows.iter().flatten().any(|c| c.contains('\u{FFFD}')));
}
