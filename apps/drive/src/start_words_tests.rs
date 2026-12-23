//! The place that `--open` names is parsed on the thread that starts the app, before a window exists.
//! The names of This PC and Quick access are words: the start thread keeps them first, or a build
//! with debug assertions stops with `[l10n] ... said with no words`.

use crate::browse::{self, Place};

fn drives() -> Vec<(String, String)> {
    vec![(String::from("home"), String::from("Home"))]
}

#[test]
fn a_place_named_at_the_start_is_parsed_with_the_words_kept() {
    // A new thread has no words, as the thread that starts the app has none.
    let found = std::thread::spawn(|| {
        let _words = crate::l10n::keep_for_start();
        let drives = drives();
        (
            browse::this_pc(),
            browse::parse_path("This PC", &drives),
            browse::parse_path("Quick access", &drives),
            browse::parse_path("Home/mail", &drives),
        )
    })
    .join()
    .expect("the parse on the start thread does not stop");
    assert_eq!(found.0, {
        let _words = crate::l10n::in_english();
        browse::this_pc()
    });
    assert_eq!(found.1, Some(Place::ThisPc));
    assert_eq!(found.2, Some(Place::QuickAccess));
    assert_eq!(found.3, Some(Place::folder("home", "mail/")));
}
