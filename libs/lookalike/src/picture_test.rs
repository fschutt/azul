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
fn two_names_that_a_person_takes_for_one_are_read_the_same() {
    for (name, others) in [
        ("Carl", &["CARL", "Саrl", "CarI", "Car1", "Car|", "СаrӀ", "\u{ff23}\u{ff41}\u{ff52}\u{ff4c}", "\u{1d402}\u{1d41a}\u{1d42b}\u{1d425}", "C a-r.l", "Carl\u{2800}\u{3164}"][..]),
        ("Ben", &["Веn", "Веп", "B\u{200d}en"][..]),
        ("Dora", &["D0ra", "Dоrа"][..]),
        ("Bernd", &["Bemd"][..]),
        ("Zoë", &["Zoe\u{308}", "ZOE\u{308}"][..]),
        ("Jürgen", &["Ju\u{308}rgen"][..]),
        ("Андрей", &["Андреи\u{306}"][..]),
        ("\u{1f642}", &["\u{1f642}\u{fe0f}"][..]),
    ] {
        for other in others {
            assert!(NameAsRead::of(name).is(&NameAsRead::of(other)), "{name} {other:?}");
        }
    }
    let honest = [
        "Carl", "Karl", "Carla", "Ben", "Dora", "Zoë", "Jürgen", "Hans", "Nina", "Maria", "Иван", "Андрей", "Нина", "Ηλίας", "Νίκος", "田中", "أحمد",
        "\u{1f642}", "\u{1f389}",
    ];
    for (at, one) in honest.iter().enumerate() {
        for other in &honest[at + 1..] {
            assert!(!NameAsRead::of(one).is(&NameAsRead::of(other)), "{one} {other}");
        }
    }
    assert!(!NameAsRead::of(" \u{2800}\u{3164}").is(&NameAsRead::of("Carl")));
}

/// Capitals of other alphabets that look like a Latin one while their small letters look like another: whoever writes one in front of a
/// name has the same name for everybody who reads it. In capitals and in small letters a name is the same one all the same.
#[test]
fn a_capital_is_read_as_what_it_looks_like() {
    for (name, others) in [
        ("Hans", &["Ηans", "ᎻANS", "Ⲏans"][..]),
        ("Maria", &["Μaria", "Ϻaria"][..]),
        ("Nina", &["Νina", "Ⲛina"][..]),
        ("Yvonne", &["Υvonne", "Ϋvonne"][..]),
        ("Greta", &["Ԍreta", "Ꮐreta"][..]),
        ("Emil", &["Έmil"][..]),
        ("Theo", &["Ꭲheo", "Ⲧheo"][..]),
        ("Carl", &["Car\u{2223}", "Car\u{2502}", "Car\u{ff5c}", "Car\u{ffe8}"][..]),
        ("Ελένη", &["ΕΛΈΝΗ", "ελένη", "Eλένη"][..]),
        ("Άννα", &["ΆΝΝΑ", "άννα"][..]),
        ("Νίκος", &["Nίκος"][..]),
    ] {
        for other in others {
            assert!(NameAsRead::of(name).is(&NameAsRead::of(other)), "{name} {other:?}");
        }
    }
}

/// One table for both: a letter that is read as an ASCII one is read so in a name.
#[test]
fn a_name_is_read_by_the_same_letters_as_a_single_one() {
    for c in (0x21..0x1_FFFF).filter_map(char::from_u32) {
        if let Some(read) = read_as_ascii(c) {
            let (name, letter) = (NameAsRead::of(&c.to_string()), NameAsRead::of(&read.to_string()));
            assert!(name.is(&letter), "{c} U+{:04X}: {name:?} {letter:?}", u32::from(c));
        }
    }
}

#[test]
fn a_letter_of_another_alphabet_is_read_as_the_ascii_one() {
    for (c, read) in [
        ('a', 'A'), ('7', '7'), ('Е', 'E'), ('е', 'E'), ('В', 'B'), ('М', 'M'), ('Т', 'T'), ('Ι', 'I'), ('І', 'I'),
        ('\u{ff24}', 'D'), ('\u{ff18}', '8'), ('\u{1d7d6}', '8'), ('\u{1d403}', 'D'),
        // (capitals whose small letters look like an n, a u, a v and a u)
        ('Η', 'H'), ('Μ', 'M'), ('Ν', 'N'), ('Υ', 'Y'), ('Ԍ', 'G'), ('η', 'N'), ('ν', 'V'),
    ] {
        assert_eq!(read_as_ascii(c), Some(read), "{c}");
    }
    // (a stroke that is a sign stands between the columns of a table, and is no letter of a number)
    for c in ['ä', 'É', '-', ' ', '中', 'Ж', 'З', 'ß', 'Ή', '|', '\u{2502}'] {
        assert_eq!(read_as_ascii(c), None, "{c}");
    }
}
