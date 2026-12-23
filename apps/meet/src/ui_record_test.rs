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
    let runs = View { runs: true, mark: String::from("Ada"), ..View::default() };
    let asked = View { asks: vec![(7, String::from("Ada"))], ..runs.clone() };
    let inside = View { inside: String::from("Ada"), inside_of: vec![7], ..runs.clone() };
    let leaving = View { leaving: String::from("Ada"), ..runs.clone() };
    let both = View { leaving: String::from("Ben"), ..inside.clone() };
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

#[test]
fn a_shelf_is_there_only_with_something_on_it() {
    let _words = crate::l10n::in_english();
    assert!(shelf(&[], &data()).is_none());
    let one = record_run::Kept { path: std::path::PathBuf::from("1.wav"), title: String::from("1"), note: String::new(), to_delete: true };
    assert!(shelf(&[one], &data()).is_some());
}
