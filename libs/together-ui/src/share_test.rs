//! What the Share sheet and the status bar say: the links and their ends, and a text that is somebody's copy.

use azul_appkit::l10n;

use super::*;

fn day(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).unwrap()
}

/// `f` with the sheet's words in `language`.
fn said<T>(language: &str, f: impl FnOnce() -> T) -> T {
    let _words = l10n::keep_in(&l10n::sources(&[("en", EN), ("de", DE)]), language);
    f()
}

fn copy_of(from: Maker, percent: u8) -> Source {
    Source::Copy { from, percent }
}

#[test]
fn a_link_that_lets_people_comment_is_listed_as_long_as_there_is_one() {
    let rows = |comment| link_rows(|right| if right == Right::Comment { comment } else { Links::Missing });
    let rights = |rows: Vec<(Right, Links)>| rows.into_iter().map(|(right, _)| right).collect::<Vec<_>>();
    assert_eq!(rights(rows(Links::Missing)), [Right::Edit, Right::Read]);
    for stands in [Links::UntilTurnedOff, Links::Until(1), Links::Ending] {
        assert_eq!(rows(stands), [(Right::Edit, Links::Missing), (Right::Comment, stands), (Right::Read, Links::Missing)]);
    }
}

#[test]
fn the_sheet_says_until_when_a_link_opens_the_document() {
    // Noon, so that it is the same day in most places of the world: 20 January 2027.
    let noon = 1_800_446_400;
    let today = day(2026, 12, 29);
    let ends = |language| said(language, || [Links::Until(noon), Links::Ending, Links::UntilTurnedOff].map(|links| end_words(links, today)));
    assert_eq!(ends("en-US"), [Some("until 20 Jan 2027".into()), Some("Turning off...".into()), None]);
    assert_eq!(ends("de-DE"), [Some("bis 20. Jan. 2027".into()), Some("Wird deaktiviert ...".into()), None]);
    // The time comes from another device: one that no calendar has says nothing, and stops nothing.
    assert_eq!(said("en-US", || end_words(Links::Until(u64::MAX), today)), None);
}

#[test]
fn the_window_says_whose_copy_the_text_is_and_until_when_it_is_unchecked() {
    let anna = copy_of(Maker::Member("Anna".into()), 40);
    assert_eq!(
        said("en-US", || state_words(Says::Live, &anna)),
        ["This text is a copy from Anna. It is unchecked until this device has read all saved changes: 40% so far."]
    );
    assert_eq!(
        said("de-DE", || state_words(Says::Live, &anna)),
        ["Dieser Text ist eine Kopie von Anna. Er ist ungeprüft, bis dieses Gerät alle gespeicherten Änderungen gelesen hat: bisher 40 %."]
    );
    // Without a network it is said as well: then it stays unchecked for longer.
    let offline = said("en-US", || state_words(Says::Offline, &copy_of(Maker::Unknown, 0)));
    assert_eq!(offline.len(), 2, "{offline:?}");
    assert!(offline[1].starts_with("This text is a copy from somebody else."), "{offline:?}");
    // The document is not open to this person any more: there is no "until".
    let over = said("en-US", || state_words(Says::Over, &copy_of(Maker::Me, 40)));
    assert_eq!(over[1], "This text is a copy from one of your devices that this device could not check.");
    assert!(said("en-US", || state_words(Says::Live, &Source::Changes)).is_empty());
}
