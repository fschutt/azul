use azoffice::open::Origin;

use super::*;

#[test]
fn a_file_that_was_not_a_package_as_it_came_says_how_it_was_read() {
    crate::l10n::keep(&crate::l10n::sources(&[]));
    assert_eq!(origin_note(Origin::Legacy), Some(legacy_note()));
    assert_eq!(origin_note(Origin::Recovered), Some(recovered_note()));
    for origin in [Origin::Package, Origin::Decrypted, Origin::Renamed] {
        assert_eq!(origin_note(origin), None, "{origin:?}");
    }
    // the two notes are sentences, not keys, and say different things
    assert_ne!(legacy_note(), recovered_note());
    assert!(recovered_note().contains("end of this file is missing"), "{}", recovered_note());
}
