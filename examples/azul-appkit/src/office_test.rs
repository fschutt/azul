use azoffice::open::Origin;

use super::*;

#[test]
fn a_file_that_was_not_a_package_as_it_came_says_how_it_was_read() {
    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    assert_eq!(origin_note(Origin::Legacy), Some(legacy_note()));
    assert_eq!(origin_note(Origin::Recovered), Some(recovered_note()));
    for origin in [Origin::Package, Origin::Decrypted, Origin::Renamed] {
        assert_eq!(origin_note(origin), None, "{origin:?}");
    }
    // the two notes are sentences, not keys, and say different things
    assert_ne!(legacy_note(), recovered_note());
    assert!(recovered_note().contains("end of this file is missing"), "{}", recovered_note());
}

#[test]
fn a_forged_sheet_size_and_a_workbook_that_asks_too_much_work_are_said_in_words_in_both_languages() {
    use azoffice::package::Refusal;

    let _words = crate::l10n::keep(&crate::l10n::sources(&[]));
    let size = Refusal::SheetTooBig { rows: 4_294_967_295, columns: 65_535, max: 22_020_096 };
    let work = Refusal::TooMuchWork { reads: 7_580_601_600, max: 4_000_000_000 };
    let _language = crate::l10n::set_locale("en-US");
    assert_eq!(
        refusal(&size),
        "This old workbook says its sheet has 4294967295 rows and 65535 columns. That is more than this app can hold (22020096 cells), so the file is damaged. It was not opened."
    );
    assert_eq!(refusal(&work), "Calculating this workbook would take far too long: its formulas read about 7581 million cells, and the most this app calculates is 4000 million.");
    let _language = crate::l10n::set_locale("de-DE");
    let (size_de, work_de) = (refusal(&size), refusal(&work));
    let _language = crate::l10n::set_locale("en-US");
    assert!(size_de.starts_with("Diese alte Arbeitsmappe behauptet, ihr Blatt habe 4294967295 Zeilen und 65535 Spalten."), "{size_de}");
    assert!(work_de.contains("etwa 7581 Millionen Zellen") && work_de.contains("höchstens 4000 Millionen"), "{work_de}");
}
