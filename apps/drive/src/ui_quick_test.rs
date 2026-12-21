use super::*;

/// The strip is Search, Undo, Paste and New folder from the top down: the last, the command used
/// most, is the nearest to the bottom of the rail, where the thumb rests; a button's tag is its place.
#[test]
fn the_strip_runs_from_search_down_to_new_folder_and_a_tag_is_the_place() {
    assert_eq!(
        ORDER,
        [Quick::Search, Quick::Undo, Quick::Paste, Quick::NewFolder]
    );
    for (place, quick) in ORDER.iter().enumerate() {
        assert_eq!(quick.tag(), place);
        assert_eq!(Quick::of_tag(place), Some(*quick));
    }
    assert_eq!(Quick::of_tag(ORDER.len()), None, "a tag the strip never gave names nothing");
    assert_eq!(Quick::of_tag(usize::MAX), None);
}

/// A button runs the ribbon's command: the same `Action` its twin there runs; Search is the command
/// line's and has none.
#[test]
fn a_button_runs_the_command_its_ribbon_twin_runs() {
    assert_eq!(Quick::Search.action(), None);
    assert_eq!(Quick::Undo.action(), Some(Action::Undo));
    assert_eq!(Quick::Paste.action(), Some(Action::Paste));
    assert_eq!(Quick::NewFolder.action(), Some(Action::NewFolder));
}

/// Every button names its icon and its name's key: no two share an icon, and the icons are the
/// ribbon's.
#[test]
fn every_button_has_its_own_icon_and_its_own_name() {
    let icons: Vec<&str> = ORDER.iter().map(|quick| quick.icon()).collect();
    let keys: Vec<&str> = ORDER.iter().map(|quick| quick.key()).collect();
    for list in [&icons, &keys] {
        let mut sorted = list.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), ORDER.len(), "{list:?}");
    }
    assert_eq!(Quick::Paste.icon(), "content_paste");
    assert_eq!(Quick::Undo.icon(), "undo");
    assert!(keys.iter().all(|key| key.starts_with("azdrive-")));
}

/// A command the window cannot do now is dimmed with its reason; the others, and Search always,
/// are plain.
#[test]
fn a_command_that_cannot_run_is_dimmed_with_the_windows_reason() {
    let free = specs(&Whys::default());
    assert_eq!(free.len(), ORDER.len());
    assert!(free.iter().all(|(_, why)| why.is_none()));

    let none_to_undo = Whys {
        undo: Some(String::from("Nothing to undo.")),
        paste: Some(String::from("Nothing was copied.")),
        new_folder: None,
    };
    let dimmed = specs(&none_to_undo);
    assert_eq!(dimmed[0], (Quick::Search, None), "search is always there for the asking");
    assert_eq!(dimmed[1], (Quick::Undo, Some(String::from("Nothing to undo."))));
    assert_eq!(dimmed[2], (Quick::Paste, Some(String::from("Nothing was copied."))));
    assert_eq!(dimmed[3], (Quick::NewFolder, None));

    // Whatever the window says of Search is ignored: a folder that cannot be searched is not one
    // the strip knows of.
    let all = Whys {
        undo: Some(String::from("a")),
        paste: Some(String::from("b")),
        new_folder: Some(String::from("c")),
    };
    assert_eq!(specs(&all)[0].1, None);
}

/// A dimmed button's name is the command's and then the reason; a plain one's is the command's alone.
#[test]
fn a_dimmed_buttons_name_says_why() {
    let _words = crate::l10n::in_english();
    let plain = name_of(Quick::Paste, None);
    assert!(!plain.contains(':'), "{plain}");
    let dimmed = name_of(Quick::Paste, Some("Nothing was copied."));
    assert_eq!(dimmed, format!("{plain}: Nothing was copied."));
}

/// The reason is a key of the resources: the tooltip said "Paste: azdrive-why-nothing-to-paste".
#[test]
fn a_dimmed_buttons_reason_is_said_in_words_not_as_its_key() {
    let _words = crate::l10n::in_english();
    let dimmed = name_of(Quick::Paste, Some("azdrive-why-nothing-to-paste"));
    assert!(!dimmed.contains("azdrive-"), "{dimmed}");
    assert!(dimmed.contains("Clipboard is empty"), "{dimmed}");
}
