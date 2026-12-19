//! The commands the ribbon's tables build: the right editor command behind each helper.

use azul::widgets::{RichBlockKind, RichCheck, RichFormat, RichTextCommand};

use super::*;

#[test]
fn a_heading_toggles_the_heading_kind_of_its_level() {
    assert_eq!(heading(2), Action::Command(RichTextCommand::ToggleKind(RichBlockKind::Heading(2))));
    assert_ne!(heading(1), heading(3));
}

#[test]
fn the_list_helpers_toggle_the_list_kinds_at_the_top_level_and_the_check_list_starts_unticked() {
    assert_eq!(bullets(), Action::Command(RichTextCommand::ToggleKind(RichBlockKind::Bullet(0))));
    assert_eq!(numbers(), Action::Command(RichTextCommand::ToggleKind(RichBlockKind::Numbered(0))));
    assert_eq!(
        checklist(),
        Action::Command(RichTextCommand::ToggleKind(RichBlockKind::Check(RichCheck { indent: 0, checked: false })))
    );
}

#[test]
fn a_format_helper_toggles_that_format() {
    assert_eq!(format(RichFormat::Bold), Action::Command(RichTextCommand::ToggleFormat(RichFormat::Bold)));
    assert_ne!(format(RichFormat::Bold), format(RichFormat::Italic));
}

#[test]
fn a_code_block_is_an_empty_code_block_kind() {
    match code_block() {
        Action::Command(RichTextCommand::ToggleKind(RichBlockKind::Code(language))) => assert_eq!(language.as_str(), ""),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_command_that_works_on_the_notes_shows_them_again_and_the_settings_commands_keep_the_page() {
    assert!(keeps_the_pages(&Action::Settings));
    assert!(keeps_the_pages(&Action::Shortcuts));
    assert!(keeps_the_pages(&Action::Palette));
    assert!(keeps_the_pages(&Action::CloseWindow));
    assert!(!keeps_the_pages(&Action::NewPage));
    assert!(!keeps_the_pages(&Action::History));
    assert!(!keeps_the_pages(&Action::Open("a".into())));
}
