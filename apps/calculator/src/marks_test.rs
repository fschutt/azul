use super::*;

const EN: Marks = Marks { decimal: '.', group: ',' };
const DE: Marks = Marks { decimal: ',', group: '.' };

#[test]
fn a_number_is_shown_with_the_marks_of_the_language() {
    assert_eq!(DE.shown("1,280 \u{d7} 0.19"), "1.280 \u{d7} 0,19");
    assert_eq!(DE.shown("-1,234,567.5e+3"), "-1.234.567,5e+3");
    assert_eq!(DE.shown("0."), "0,", "a number being typed");
    assert_eq!(DE.shown("1 fl. oz = 29.5735 ml"), "1 fl. oz = 29,5735 ml");
    assert_eq!(EN.shown("1,280 \u{d7} 0.19"), "1,280 \u{d7} 0.19");
}

#[test]
fn a_decimal_comma_is_never_dropped() {
    for marks in [EN, DE] {
        assert_eq!(marks.read("3,5"), "3.5");
        assert_eq!(marks.read("0,125"), "0.125");
        assert_eq!(marks.read("1.234,56"), "1234.56");
        assert_eq!(marks.read("1,234.56"), "1234.56");
        assert_eq!(marks.read("1.234.567"), "1234567");
        assert_eq!(marks.read("3.5"), "3.5");
    }
}

#[test]
fn one_mark_before_three_digits_is_read_as_the_language_writes_it() {
    assert_eq!(DE.read("1.234"), "1234");
    assert_eq!(DE.read("1,234"), "1.234");
    assert_eq!(EN.read("1.234"), "1.234");
    assert_eq!(EN.read("1,234"), "1234");
    assert_eq!(DE.read("0.125"), "0.125", "no group starts with a zero");
}

#[test]
fn an_expression_keeps_what_is_no_number() {
    assert_eq!(DE.read("1.280 x 0,19"), "1280 x 0.19");
    assert_eq!(DE.read("sin(2,5) + ,5"), "sin(2.5) + .5");
    assert_eq!(DE.read("5,"), "5.");
    assert_eq!(DE.read("abc, d"), "abc, d");
    assert_eq!(DE.read("21.12.2026"), "21.12.2026", "a date is no number");
}

#[test]
fn what_is_shown_is_read_back() {
    for text in ["1,234.5", "0.19", "12", "1,234,567", "999.125", "1,234"] {
        let plain = text.replace(',', "");
        assert_eq!(DE.read(&DE.shown(text)), plain, "{text}");
        assert_eq!(EN.read(&EN.shown(text)), plain, "{text}");
    }
}

#[test]
fn the_marks_follow_the_language() {
    let _words = azul_appkit::l10n::keep_in(&crate::l10n::sources(), "de-DE");
    assert_eq!(Marks::now(), DE);
    assert_eq!(shown("1,234.5"), "1.234,5");
}

/// The language is switched while the converter is open: the number stays the number.
#[test]
fn a_number_typed_in_one_language_is_the_same_number_in_the_other() {
    assert_eq!(EN.rewritten("42,195", DE), "42.195");
    assert_eq!(DE.rewritten("42.195", EN), "42,195");
    assert_eq!(DE.rewritten("42,", DE), "42,", "as typed while the language stays");
    assert_eq!(DE.rewritten("", EN), "");
}
