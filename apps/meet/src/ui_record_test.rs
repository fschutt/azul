use super::*;

const WIDE: Window = Window { w: 1280.0, h: 800.0, phone: false, left: 80.0, right: 100.0, keyboard: 0.0 };
const PHONE: Window = Window { w: 411.0, h: 860.0, phone: true, left: 0.0, right: 0.0, keyboard: 0.0 };

fn data() -> RefAny {
    RefAny::new(0u8)
}

#[test]
fn nothing_is_shown_and_nothing_is_taken_while_nobody_records() {
    let none = View::default();
    assert!(strip(&none, &data(), &WIDE).is_none());
    assert_eq!(below(&none, &WIDE), WIDE);
}

#[test]
fn the_strip_takes_its_height_from_the_page_and_has_no_way_to_shut_it() {
    let _words = crate::l10n::in_english();
    let runs = View { runs: true, mark: vec![String::from("Ada")], ..View::default() };
    let asked = View { asks: vec![(7, String::from("Ada"))], ..runs.clone() };
    let inside = View { inside: vec![String::from("Ada")], inside_of: vec![7], ..runs.clone() };
    let leaving = View { leaving: vec![String::from("Ada")], ..runs.clone() };
    let both = View { leaving: vec![String::from("Ben")], ..inside.clone() };
    for window in [WIDE, PHONE] {
        let mut last = 0.0;
        for rec in [&runs, &asked] {
            let taken = height(rec, window.w);
            assert!(taken > last, "the question has a place of its own");
            last = taken;
        }
        assert_eq!(height(&both, window.w) - height(&inside, window.w), PLAIN, "one line does not hide the other");
        for rec in [&runs, &asked, &inside, &leaving, &both] {
            assert!(strip(rec, &data(), &window).is_some());
            let page = below(rec, &window);
            assert_eq!(page.h + height(rec, window.w), window.h, "nothing lies over it");
            assert_eq!((page.left, page.right), (0.0, 0.0), "the window's controls stand beside the strip");
        }
    }
}

/// A phone 360 px wide.
const SMALL: Window = Window { w: 360.0, ..PHONE };

fn on(window: &Window, names: &[&str]) -> String {
    let names: Vec<String> = names.iter().map(|name| (*name).to_string()).collect();
    some_of(&names, line_width(window)).replace(NO_BREAK, " ")
}

/// Somebody records who calls himself Carl, and so do others. His id is not what the line has no room for.
#[test]
fn with_many_who_record_some_names_and_a_number_show_and_every_name_with_its_id() {
    let _words = crate::l10n::in_english();
    let carl = direct::with_id("Carl", "1398f62c6d");
    let four = ["Ada", carl.as_str(), "Benjamin", "Cleopatra"];
    assert_eq!(on(&SMALL, &four), "Ada, Carl (1398f62c6d) and 2 more");
    assert_eq!(on(&WIDE, &four), "Ada, Carl (1398f62c6d), Benjamin and Cleopatra");
    assert_eq!(on(&SMALL, &[carl.as_str()]), carl);
    // a screen reader says them all
    let rec = View { runs: true, mark: four.iter().map(|name| (*name).to_string()).collect(), ..View::default() };
    assert_eq!(mark_words(&rec, |names| and_list(names.to_vec())), "Recording: Ada, Carl (1398f62c6d), Benjamin and Cleopatra.");
    // eight with one name; pictures are the widest letters
    let pictures = format!("C{}", "\u{1f642}".repeat(16));
    for name in ["Carl", "Carl who has a very long name", pictures.as_str()] {
        let all: Vec<String> = (0..8).map(|n| direct::with_id(name, &format!("{n}398f62c6d"))).collect();
        for window in [SMALL, PHONE, Window { w: 640.0, ..WIDE }, WIDE] {
            for many in 1..=all.len() {
                let line = line_width(&window);
                let text = some_of(&all[..many], line);
                assert!(width_of(&text) <= line, "one line holds it: {text}");
                let shown = text.matches("398f62c6d)").count();
                assert!(shown > 0 && shown == text.matches('C').count(), "{text}");
                assert!(shown == many || text.ends_with(&format!(" and {} more", many - shown)), "{text}");
                assert!(!text.contains(" ("), "no line breaks before the id: {text}");
            }
        }
    }
    let _language = azul_appkit::l10n::set_locale("de-DE");
    assert_eq!(on(&SMALL, &four), "Ada, Carl (1398f62c6d) und 2 weitere");
    let _language = azul_appkit::l10n::set_locale("en-US");
}

#[test]
fn a_shelf_is_there_only_with_something_on_it() {
    let _words = crate::l10n::in_english();
    assert!(shelf(&[], &data()).is_none());
    let one = record_run::Kept { path: std::path::PathBuf::from("1.wav"), title: String::from("1"), note: String::new(), to_delete: true };
    assert!(shelf(&[one], &data()).is_some());
}
