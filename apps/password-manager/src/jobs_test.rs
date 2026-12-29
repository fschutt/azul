//! What the dialogs of the system say of AzPasswordManager.

use super::*;

/// AzPasswordManager is English on a German computer: its words in the German dialog of the system
/// are German, and the window stays English.
#[test]
fn the_dialog_of_the_system_speaks_the_language_of_the_system() {
    let _english = crate::l10n::in_english();
    let unlock = prompt_words("de-DE", &Why::Unlock("Familie"));
    assert_eq!(unlock.reason, "Den Tresor „Familie“ entsperren");
    assert_eq!(unlock.cancel, "Das Passwort verwenden");
    let store = prompt_words("de-DE", &Why::Store);
    assert_eq!(store.reason, "Das Entsperren dieses Tresors mit diesem Gerät einschalten");
    assert_eq!(t("azpasswordmanager-use-password"), "Use the password");
}
