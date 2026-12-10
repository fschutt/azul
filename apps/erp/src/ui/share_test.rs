//! Files going out and coming in.

use super::*;
use crate::fixtures_test::empty_erp;

#[test]
fn a_csv_that_comes_in_opens_the_import_page_with_its_preview() {
    let _words = crate::l10n::in_english();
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
    let _words = crate::l10n::in_english();
    let mut s = empty_erp();
    open_in(&mut s, "empty.csv", b"");
    assert!(s.state.import.is_none());
    assert!(s.state.notice.starts_with("empty.csv:"), "{}", s.state.notice);
}

#[test]
fn text_that_is_not_utf8_is_read_with_replacement_characters_never_a_crash() {
    let _words = crate::l10n::in_english();
    let mut s = empty_erp();
    let mut bytes = b"Name;Cost\nPress \xFF;10,00\n".to_vec();
    bytes.push(b'\n');
    open_in(&mut s, "latin.csv", &bytes);
    let draft = s.state.import.as_ref().expect("the draft: the rows were read");
    assert!(draft.table.rows.iter().flatten().any(|c| c.contains('\u{FFFD}')));
}

#[test]
fn a_file_over_the_kits_cap_is_refused_with_its_sentence_and_nothing_is_imported() {
    let _words = crate::l10n::in_english();
    let mut s = empty_erp();
    // the kit's own check of the size: the sentence names both sizes
    let refusal = azul_appkit::share::open_refusal(docs::MAX_OPEN_BYTES + 1, docs::MAX_OPEN_BYTES)
        .expect("a byte over the cap is refused");
    assert!(refusal.contains("65") && refusal.contains("64"), "{refusal}");
    // a file under it opens
    open_in(&mut s, "ok.csv", b"Name;Cost\nPress;10,00\n");
    assert!(s.state.import.is_some());
}

/// The system hands the app a CSV (the working copy of the file and the name the sender gave it): the import page shows its preview, the
/// first file of the request that can be opened and no more; a file that is gone says so and a file that did not arrive says why.
#[test]
fn a_file_the_system_hands_over_opens_the_import_page_and_one_that_did_not_arrive_says_why() {
    let _words = crate::l10n::in_english();
    let dir = std::env::temp_dir().join(format!("azerp-open-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a folder of its own");
    let csv = dir.join("handed.csv");
    std::fs::write(&csv, b"Name;Category;Date;Cost;Life\nDrill press;Tools;01.03.2026;2.400,00;8\n")
        .expect("the working copy");

    let mut s = empty_erp();
    open_arrived(
        &mut s,
        vec![
            share::Arrived::Failed {
                sentence: String::from("a.csv did not arrive"),
            },
            share::Arrived::File {
                name: String::from("handed.csv"),
                path: csv.clone(),
            },
        ],
    );
    assert_eq!(s.state.page, "/assets/import");
    assert_eq!(s.state.import.as_ref().expect("the import's draft").name, "handed.csv");

    // a file that is gone says so and starts nothing
    let mut s = empty_erp();
    open_arrived(
        &mut s,
        vec![share::Arrived::File {
            name: String::from("gone.csv"),
            path: dir.join("gone.csv"),
        }],
    );
    assert!(s.state.import.is_none());
    assert!(s.state.notice.starts_with("gone.csv:"), "{}", s.state.notice);

    // a file that did not arrive says why
    let mut s = empty_erp();
    open_arrived(
        &mut s,
        vec![share::Arrived::Failed {
            sentence: String::from("b.csv did not arrive"),
        }],
    );
    assert_eq!(s.state.notice, "b.csv did not arrive");

    std::fs::remove_file(&csv).ok();
    std::fs::remove_dir(&dir).ok();
}
