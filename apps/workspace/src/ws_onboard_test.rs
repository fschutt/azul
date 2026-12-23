use azworkspace_core::admin_model::{Chapter, Page};

use super::*;

/// The key of the words beside the title of a page, shown or behind the (?).
fn words_beside(page: Page) -> Option<&'static str> {
    match beside(page) {
        Beside::Nothing => None,
        Beside::Shown(key) | Beside::Help(key) => Some(key),
    }
}

#[test]
fn every_page_has_a_title_and_a_chapter_with_a_name() {
    let mut titles = std::collections::HashSet::new();
    for page in Page::ALL {
        assert!(title(page).starts_with("azworkspace-ob-"), "{page:?}");
        assert!(words_beside(page).is_none_or(|key| key.starts_with("azworkspace-ob-")), "{page:?}");
        assert!(titles.insert(title(page)), "two pages with the title {}", title(page));
    }
    for chapter in Chapter::ALL {
        assert!(chapter_name(chapter).starts_with("azworkspace-ob-chapter-"));
    }
    assert_eq!(Page::ALL.len(), 13);
}

#[test]
fn the_quick_answer_starts_idle() {
    assert_eq!(Transient::default().quick, Quick::Idle);
}

#[test]
fn the_pages_say_it_in_english_and_in_german_without_a_key_left_over() {
    use azul_appkit::l10n::{set_locale, t};
    let _words = crate::l10n::in_english();
    for page in Page::ALL {
        for key in std::iter::once(title(page)).chain(words_beside(page)) {
            assert_ne!(t(key), key, "{key} has no English words");
        }
    }
    let _language = set_locale("de-DE");
    for page in Page::ALL {
        for key in std::iter::once(title(page)).chain(words_beside(page)) {
            assert_ne!(t(key), key, "{key} has no German words");
        }
    }
    let _language = set_locale("en-US");
}

#[test]
fn the_storage_page_the_address_page_and_the_key_page_ask_one_question_each() {
    for page in Page::ALL {
        let asks = question_of(page).is_some();
        assert_eq!(asks, matches!(page, Page::Storage | Page::WebAddress | Page::Key), "{page:?}");
    }
    assert_eq!(QUESTIONS.len(), 3);
}

#[test]
fn a_question_has_words_in_english_and_in_german() {
    use azul_appkit::l10n::{set_locale, t};
    let _words = crate::l10n::in_english();
    let keys = |q: &Question| [q.question, q.answers[0], q.answers[1], q.lines[0], q.lines[1]];
    for question in &QUESTIONS {
        for key in keys(question) {
            assert_ne!(t(key), key, "{key} has no English words");
        }
    }
    let _language = set_locale("de-DE");
    for question in &QUESTIONS {
        for key in keys(question) {
            assert_ne!(t(key), key, "{key} has no German words");
        }
    }
    let _language = set_locale("en-US");
}
