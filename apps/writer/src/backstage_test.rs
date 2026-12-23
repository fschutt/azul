//! The File pages inside the frame.

use super::*;
use crate::app::Screen;

fn state() -> AppState {
    AppState::new(RefAny::new(()), PathBuf::from("data"), false)
}

/// Every text node under `dom`, in document order.
fn texts(dom: &Dom, out: &mut Vec<String>) {
    if let Some(t) = dom.root.node_type.get_text().into_option() {
        out.push(t.as_str().to_string());
    }
    for child in dom.children.as_ref() {
        texts(child, out);
    }
}

#[test]
fn the_pages_are_the_body_only_while_file_or_the_settings_are_asked_for() {
    let mut st = state();
    assert!(!shown(&st), "a window starts in the document");
    st.screen = Screen::Backstage;
    assert!(shown(&st));
}

#[test]
fn a_desktop_lists_the_seven_pages_in_order_with_the_settings_before_close() {
    let _words = crate::l10n::in_english();
    let mut st = state();
    st.screen = Screen::Backstage;
    let mut all = Vec::new();
    texts(&backstage(&RefAny::new(()), &st, false), &mut all);
    let order = ["Info", "New", "Open", "Save", "Export", "Settings", "Close"];
    let mut at = 0;
    for name in order {
        let found = all[at..].iter().position(|t| t == name).unwrap_or_else(|| panic!("{name} missing or out of order: {all:?}"));
        at += found + 1;
    }
}

#[test]
fn a_folder_in_the_home_folder_is_named_from_the_tilde() {
    let home = Path::new("/home/alex");
    let tilde = Path::new("~").join("Documents").join("Azlin").display().to_string();
    assert_eq!(folder_words(Path::new("/home/alex/Documents/Azlin"), Some(home)), tilde);
    assert_eq!(folder_words(Path::new("/srv/Azlin"), Some(home)), "/srv/Azlin");
    assert_eq!(folder_words(Path::new("/home/alexa/Azlin"), Some(home)), "/home/alexa/Azlin", "another person's folder");
    assert_eq!(folder_words(Path::new("/srv/Azlin"), Some(Path::new("/"))), "/srv/Azlin", "the root is nobody's home");
    assert_eq!(folder_words(Path::new("/srv/Azlin"), None), "/srv/Azlin");
}
