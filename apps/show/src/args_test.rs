//! What the bare argument names: the id of a deck in the data folder, or a `.show` file.

use super::*;

#[test]
fn a_bare_id_is_a_deck_of_the_data_folder() {
    assert_eq!(open_target("6f1c"), OpenTarget::Deck("6f1c".to_string()));
    assert_eq!(
        open_target("0b0c3a52-7a43-4f3c-9d3c-0a4f1c9b4a10"),
        OpenTarget::Deck("0b0c3a52-7a43-4f3c-9d3c-0a4f1c9b4a10".to_string())
    );
}

#[test]
fn a_name_that_ends_in_show_is_a_file_in_any_case_and_with_or_without_a_folder() {
    assert_eq!(open_target("release.show"), OpenTarget::File(PathBuf::from("release.show")));
    assert_eq!(open_target("PITCH.SHOW"), OpenTarget::File(PathBuf::from("PITCH.SHOW")));
    assert_eq!(open_target("talk.md"), OpenTarget::File(PathBuf::from("talk.md")));
    assert_eq!(open_target("talk.pptx"), OpenTarget::File(PathBuf::from("talk.pptx")));
    assert_eq!(open_target("/home/me/decks/workshop.show"), OpenTarget::File(PathBuf::from("/home/me/decks/workshop.show")));
}

#[test]
fn a_path_is_a_file_whatever_it_ends_in_and_a_windows_path_is_one_too() {
    assert_eq!(open_target("decks/old"), OpenTarget::File(PathBuf::from("decks/old")));
    assert_eq!(open_target("C:\\decks\\old"), OpenTarget::File(PathBuf::from("C:\\decks\\old")));
}

#[test]
fn blanks_round_the_argument_are_not_part_of_it() {
    assert_eq!(open_target("  6f1c \n"), OpenTarget::Deck("6f1c".to_string()));
    assert_eq!(open_target(" a.show "), OpenTarget::File(PathBuf::from("a.show")));
}
