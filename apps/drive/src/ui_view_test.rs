use azul_appkit::l10n::{keep, set_locale};

use super::*;

/// The Size column said "3 items" in a German window: the count of a folder is a message of the
/// resources like every other word of the list.
#[test]
fn a_folders_count_is_said_in_the_windows_language() {
    let _words = keep(&crate::l10n::sources());
    let _language = set_locale("de-DE");
    assert_eq!(items_text(3), "3 Elemente");
    let _language = set_locale("en-US");
    assert_eq!(items_text(3), "3 items");
    assert_eq!(items_text(1), "1 item");
}
