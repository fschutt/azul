//! Which actions leave File's page where it is.

use super::*;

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
