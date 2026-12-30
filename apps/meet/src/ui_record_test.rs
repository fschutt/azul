use super::*;

const WIDE: Window = Window { w: 1280.0, h: 800.0, phone: false, left: 80.0, right: 100.0, keyboard: 0.0, text: 1.0 };
const PHONE: Window = Window { w: 411.0, h: 860.0, phone: true, left: 0.0, right: 0.0, keyboard: 0.0, text: 1.0 };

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
    for window in [WIDE, PHONE, Window { text: 2.0, ..WIDE }] {
        let mut last = 0.0;
        for rec in [&runs, &asked] {
            let taken = height(rec, &window);
            assert!(taken > last, "the question has a place of its own");
            last = taken;
        }
        assert_eq!(height(&both, &window) - height(&inside, &window), plain_height(&window), "one line does not hide the other");
        for rec in [&runs, &asked, &inside, &leaving, &both] {
            assert!(strip(rec, &data(), &window).is_some());
            let page = below(rec, &window);
            assert_eq!(page.h + height(rec, &window), window.h, "nothing lies over it");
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

/// The system's text size makes the words of the strip larger. The boxes were made for the normal one, so the second line, with the ids of
/// the people in it, was half hidden.
#[test]
fn the_strip_grows_with_the_text_size_of_the_system() {
    let _words = crate::l10n::in_english();
    let carl = direct::with_id("Carl", "1398f62c6d");
    let rec = View { runs: true, mark: vec![carl.clone()], asks: vec![(7, carl.clone())], leaving: vec![carl.clone()], ..View::default() };
    for normal in [SMALL, PHONE, WIDE] {
        let large = Window { text: 1.3, ..normal };
        for (window, text) in [(normal, 1.0), (large, 1.3), (Window { text: 3.0, ..normal }, LARGEST)] {
            let two_lines = 2.0 * 14.0 * 1.2 * text;
            for (height, around) in [(mark_height(&window), 0.0), (plain_height(&window), 8.0)] {
                assert!(height >= two_lines + around, "{height} px for two lines of {text}");
            }
            // the words over the buttons, which are 34 px high, and the gap between them
            assert!(line_height(&window) >= two_lines + 8.0 + if is_narrow(&window) { 40.0 } else { 0.0 });
            assert!(strip(&rec, &data(), &window).is_some());
            // what is too long for a line of larger letters is cut in front of the id, too
            let name = fitted(&direct::with_id(&"W".repeat(40), "8139770ea8"), line_width(&window));
            assert!(name.ends_with("(8139770ea8)") && width_of(&name) * text <= window.w - 26.0, "{name}");
        }
        assert!(height(&rec, &large) > height(&rec, &normal));
        // the answers are both in the window, whatever the size
        let (long, short) = ("Record my voice", "Not my voice");
        let text = buttons_text(&Window { text: 3.0, ..normal }, &[long, short]);
        assert!((1.0..=LARGEST).contains(&text));
        assert!(text == 1.0 || text * (width_of(long) + width_of(short)) + 2.0 * 36.0 <= normal.w - 2.0 * SIDE, "{text}");
    }
}

/// The German question whether the own voice may be in the recording is long, and so are the words of its buttons. In a window 700 px wide
/// its end ("Auch Ihre Stimme?") was in a third line, which nobody saw.
#[test]
fn the_question_has_room_for_all_of_its_words_beside_the_buttons() {
    let _words = crate::l10n::in_english();
    let _language = azul_appkit::l10n::set_locale("de-DE");
    let (yes, no) = (t("azmeet-record-yes"), t("azmeet-record-no"));
    for text in [1.0, 1.3, 2.0] {
        for w in [640.0, 700.0, 800.0, 960.0, 1280.0, 1600.0, 1920.0] {
            let window = Window { w, text, ..WIDE };
            let room = words_width(&window, &[&yes, &no]);
            for name in [String::from("Ada"), "W".repeat(40)] {
                let asked = ask_words(&name, room);
                assert!(width_of(&asked) <= 2.0 * room, "{w} px at {text}: {} in two lines of {room}: {asked}", width_of(&asked));
            }
        }
    }
    let _language = azul_appkit::l10n::set_locale("en-US");
}

/// What a sign takes in the words of the strip, px, as the usual fonts have it.
const WIDE_SIGNS: [(char, f32); 12] = [
    ('d', 9.1),
    ('W', 14.2),
    ('Щ', 15.3),
    ('\u{1c4}', 19.9), // two capitals and a hook
    ('字', 14.0),
    ('\u{1f642}', 17.5), // a smiling face
    ('\u{102a}', 36.7), // a Burmese letter
    ('\u{2003}', 14.0), // a blank
    ('\u{2e3a}', 28.0),
    ('\u{2e3b}', 42.0), // dashes
    ('\u{1242b}', 65.0), // a number in cuneiform
    ('\u{fdfd}', 90.9),  // a sentence
];
/// The same for the three dots of a name that was cut, and for an id with the space before it.
const CUT: f32 = 14.4;
const ID: f32 = 104.5;

/// Carl calls himself something wide, so that the id behind it would fall into a third line, which nobody sees.
#[test]
fn a_wide_name_is_cut_and_the_id_behind_it_never() {
    let _words = crate::l10n::in_english();
    let windows = [SMALL, PHONE, Window { w: 640.0, ..WIDE }, WIDE];
    let real = " (8139770ea8)";
    for (sign, px) in WIDE_SIGNS {
        let name = direct::with_id(&sign.to_string().repeat(24), "8139770ea8");
        for window in windows {
            let ask = |button: &str| words_width(&window, &[button, button]);
            for line in [line_width(&window), words_width(&window, &[]), ask("Record my voice")] {
                let text = fitted(&name, line).replace(NO_BREAK, " ");
                assert!(text.ends_with(real), "{text}");
                let front: f32 = text.chars().map(|c| if c == sign { px } else if c == '\u{2026}' { CUT } else { 0.0 }).sum();
                assert!(front + ID <= line, "{text} is wider than {line} px");
            }
            // one without an id does not push out the next one's
            let two = some_of(&[sign.to_string().repeat(24), name.clone()], line_width(&window)).replace(NO_BREAK, " ");
            assert!(two.ends_with(real) || two.ends_with(" and 1 more"), "{two}");
            assert!(width_of(&two) <= line_width(&window), "{two}");
        }
    }
    // with an id of his own in the name, and in the question too
    let name = direct::with_id(&format!("Carl (1398f62c6d){}", "\u{2e3b}".repeat(7)), "8139770ea8");
    assert_eq!(on(&PHONE, &[name.as_str()]), "Carl\u{2026} (8139770ea8)");
    let asked = ask_words(&name, words_width(&PHONE, &[])).replace(NO_BREAK, " ");
    assert_eq!(asked, "Carl\u{2026} (8139770ea8) records this call. Record your voice too?");
    assert_eq!(on(&PHONE, &[direct::with_id("(Carl)", "8139770ea8").as_str()]), "\u{2026} (8139770ea8)");
    // a name that fits stays whole
    for name in ["Wilhelmine von Humboldt", "Александра Иванова", "Anna-Lena Müller 🌸", "เพชรรัตน์", "محمد عبد الله"] {
        assert_eq!(on(&PHONE, &[name]), name);
    }
}

#[test]
fn a_shelf_is_there_only_with_something_on_it() {
    let _words = crate::l10n::in_english();
    assert!(shelf(&[], &data()).is_none());
    let one = record_run::Kept { path: std::path::PathBuf::from("1.wav"), title: String::from("1"), note: String::new(), to_delete: true };
    assert!(shelf(&[one], &data()).is_some());
}
