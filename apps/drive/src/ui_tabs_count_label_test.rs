//! The name of the strip's tab button: the count of the tabs and the key of the overview in words,
//! not the characters U+2303 and U+21E7 (a screen reader reads them badly, and no face an app
//! bundles draws them).

use super::*;

#[test]
fn the_name_of_the_tab_button_says_its_keys_in_words() {
    let _words = crate::l10n::in_english();
    for count in [1, 2, 12] {
        let name = count_label_of(count);
        assert!(
            !name.contains('\u{2303}') && !name.contains('\u{21E7}'),
            "a key is a symbol in the name: {name:?}"
        );
        // The words of the count, then the keys joined by `+`, ending in the letter.
        let open = name.rfind(" (").expect("the keys follow the count in brackets");
        assert!(name.ends_with("+A)"), "{name:?}");
        let keys = &name[open + 2..name.len() - 1];
        assert_eq!(keys.split('+').count(), 3, "three keys: {name:?}");
        assert!(keys.split('+').all(|part| !part.is_empty()), "{name:?}");
        assert_eq!(keys, azul_appkit::ui::spoken_keys("Ctrl+Shift+A", false));
    }
    assert!(count_label_of(12).contains("12"), "the count is in the words");
}
