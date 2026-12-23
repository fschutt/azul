use super::*;

#[test]
fn letters_that_look_the_same_have_one_picture() {
    for (a, b) in [
        ("paypal", "paypa1"),
        ("paypal", "pаypаl"),
        ("paypal", "раураӏ"),
        ("google", "g00gle"),
        ("amazon", "arnazon"),
        ("microsoft", "rnicrosoft"),
        ("microsoft", "місrоsоft"),
        ("netflix", "netfl\u{131}x"),
        ("commerzbank", "соmmеrzьаnk"),
        ("web", "vveb"),
    ] {
        let (x, y) = (bare(&with_accents(a)), bare(&with_accents(b)));
        if b == "соmmеrzьаnk" {
            assert_ne!(x, y, "a soft sign is no b in small letters");
        } else {
            assert_eq!(x, y, "{a} {b}");
        }
    }
    assert_ne!(with_accents("müller"), with_accents("muller"));
    assert_eq!(bare(&with_accents("müller")), bare(&with_accents("muller")));
}

#[test]
fn what_makes_two_names_alike_has_a_kind() {
    for (typed, known, kind) in [
        ("paypa1", "paypal", Trick::Figures),
        ("rnodem", "modem", Trick::Shapes),
        ("modern", "modem", Trick::Shapes),
        ("müller", "muller", Trick::Accents),
        ("strasse", "straße", Trick::Accents),
        ("mäil", "mail", Trick::Accents),
        ("pаypal", "paypal", Trick::Foreign),
        ("netfl\u{131}x", "netflix", Trick::Accents),
        ("brașov", "brasov", Trick::Accents),
    ] {
        assert_eq!(trick(typed, known), kind, "{typed}");
    }
}

#[test]
fn typing_errors_are_counted_by_the_letter() {
    assert_eq!(letters("ama"), "ama", "m stays one letter");
    assert_eq!(letters("PayPa1"), "paypal");
    assert_eq!(letters("a\u{200D}b"), "ab");
}

#[test]
fn two_alphabets_in_one_word_are_noticed() {
    assert!(is_mixed("pаypal"));
    assert!(!is_mixed("paypal"));
    assert!(!is_mixed("müller"));
    assert!(!is_mixed("почта"));
    assert!(!is_mixed("日本shop"));
}

#[test]
fn a_letter_of_another_alphabet_is_read_as_the_ascii_one() {
    for (c, read) in [
        ('a', 'A'), ('7', '7'), ('Е', 'E'), ('е', 'E'), ('В', 'B'), ('М', 'M'), ('Т', 'T'), ('Ι', 'I'), ('І', 'I'),
        ('\u{ff24}', 'D'), ('\u{ff18}', '8'), ('\u{1d7d6}', '8'), ('\u{1d403}', 'D'),
    ] {
        assert_eq!(read_as_ascii(c), Some(read), "{c}");
    }
    for c in ['ä', 'É', '-', ' ', '中', 'Ж', 'ß'] {
        assert_eq!(read_as_ascii(c), None, "{c}");
    }
}
