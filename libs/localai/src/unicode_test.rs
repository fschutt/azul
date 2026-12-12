use crate::unicode::{is_letter, nfc};

/// (text, its NFC), made with Python's unicodedata (Unicode 17).
static NFC_CASES: [(&str, &str); 71] = [
    ("a\u{308}", "\u{E4}"),
    ("o\u{302}\u{323}", "\u{1ED9}"),
    ("\u{1100}\u{1161}\u{11A8}", "\u{AC01}"),
    ("\u{212B}", "\u{C5}"),
    ("\u{2126}", "\u{3A9}"),
    ("\u{1E9B}\u{323}", "\u{1E9B}\u{323}"),
    ("e\u{301}", "\u{E9}"),
    ("Ame\u{301}lie", "Am\u{E9}lie"),
    ("u\u{308}ber", "\u{FC}ber"),
    ("A\u{30A}", "\u{C5}"),
    ("\u{FB01}", "\u{FB01}"),
    ("A", "A"),
    ("AN", "AN"),
    ("A\u{327}\u{327}\u{300}c", "\u{C0}\u{327}\u{327}c"),
    ("E\u{300}\u{B3E}", "\u{C8}\u{B3E}"),
    ("E\u{308}\u{F72}", "\u{CB}\u{F72}"),
    ("N", "N"),
    ("O\u{308}\u{328}", "\u{1EA}\u{308}"),
    ("O\u{308}\u{1161}", "\u{D6}\u{1161}"),
    ("a", "a"),
    ("c\u{64B}\u{3099}\u{304}", "c\u{3099}\u{64B}\u{304}"),
    ("e", "e"),
    ("eA", "eA"),
    ("e\u{301}\u{627}", "\u{E9}\u{627}"),
    ("e\u{64B}", "e\u{64B}"),
    ("i", "i"),
    ("iO", "iO"),
    ("n\u{323}\u{93C}", "\u{1E47}\u{93C}"),
    ("n\u{93C}\u{304}\u{3099}", "n\u{93C}\u{3099}\u{304}"),
    ("n\u{309A}", "n\u{309A}"),
    ("o", "o"),
    ("o\u{302}", "\u{F4}"),
    ("s\u{F72}\u{323}", "\u{1E63}\u{F72}"),
    ("s\u{3099}", "s\u{3099}"),
    ("u\u{327}\u{F72}\u{323}", "\u{1EE5}\u{F72}\u{327}"),
    ("z", "z"),
    ("z\u{328}\u{323}", "\u{1E93}\u{328}"),
    ("z\u{93C}\u{93C}\u{302}N", "\u{1E91}\u{93C}\u{93C}N"),
    ("\u{5D0}\u{303}", "\u{5D0}\u{303}"),
    ("\u{5D0}\u{323}\u{B3E}e", "\u{5D0}\u{323}\u{B3E}e"),
    ("\u{5D0}\u{B3E}", "\u{5D0}\u{B3E}"),
    ("\u{5D0}\u{F72}\u{64B}\u{302}\u{212B}", "\u{5D0}\u{64B}\u{F72}\u{302}\u{C5}"),
    ("\u{627}\u{B3E}\u{11A8}", "\u{627}\u{B3E}\u{11A8}"),
    ("\u{915}\u{308}\u{1161}", "\u{915}\u{308}\u{1161}"),
    ("\u{915}\u{5B4}\u{F71}\u{11A8}", "\u{915}\u{5B4}\u{F71}\u{11A8}"),
    ("\u{915}\u{5B4}\u{AC00}", "\u{915}\u{5B4}\u{AC00}"),
    ("\u{B3E}", "\u{B3E}"),
    ("\u{B47}\u{302}\u{323}\u{F71}", "\u{B47}\u{F71}\u{323}\u{302}"),
    ("\u{B47}\u{3099}\u{3099}\u{3099}\u{AC01}", "\u{B47}\u{3099}\u{3099}\u{3099}\u{AC01}"),
    ("\u{1100}\u{5B4}\u{F71}\u{64B}", "\u{1100}\u{5B4}\u{64B}\u{F71}"),
    ("\u{1161}", "\u{1161}"),
    ("\u{1161}\u{303}", "\u{1161}\u{303}"),
    ("\u{1161}\u{B56}\u{328}", "\u{1161}\u{B56}\u{328}"),
    ("\u{11A8}\u{302}\u{302}\u{345}", "\u{11A8}\u{302}\u{302}\u{345}"),
    ("\u{11A8}\u{345}A", "\u{11A8}\u{345}A"),
    ("\u{11A8}\u{5B4}\u{93C}", "\u{11A8}\u{93C}\u{5B4}"),
    ("\u{1E9B}\u{328}", "\u{1E9B}\u{328}"),
    ("\u{1E9B}\u{F72}\u{345}\u{AC00}", "\u{1E9B}\u{F72}\u{345}\u{AC00}"),
    ("\u{2126}\u{B56}\u{302}", "\u{3A9}\u{B56}\u{302}"),
    ("\u{212B}", "\u{C5}"),
    ("\u{212B}\u{327}", "\u{C5}\u{327}"),
    ("\u{3042}", "\u{3042}"),
    ("\u{3042}\u{300}", "\u{3042}\u{300}"),
    ("\u{3042}\u{30AB}", "\u{3042}\u{30AB}"),
    ("\u{AC00}O", "\u{AC00}O"),
    ("\u{AC00}\u{308}\u{B56}\u{345}", "\u{AC00}\u{308}\u{B56}\u{345}"),
    ("\u{AC00}\u{F72}\u{303}\u{915}", "\u{AC00}\u{F72}\u{303}\u{915}"),
    ("\u{AC01}", "\u{AC01}"),
    ("\u{AC01}\u{302}\u{3099}", "\u{AC01}\u{3099}\u{302}"),
    ("\u{AC01}\u{93C}\u{30AB}", "\u{AC01}\u{93C}\u{30AB}"),
    ("\u{AC01}\u{B56}\u{302}", "\u{AC01}\u{B56}\u{302}"),
];

/// (one character, whether its general category is L*), from Python's unicodedata.
static LETTERS: [(&str, bool); 36] = [
    ("a", true),
    ("Z", true),
    ("\u{E9}", true),
    ("\u{DF}", true),
    ("\u{3A9}", true),
    ("\u{44F}", true),
    ("\u{4E2D}", true),
    ("\u{3042}", true),
    ("\u{30A2}", true),
    ("\u{D55C}", true),
    ("\u{627}", true),
    ("\u{5D0}", true),
    ("\u{915}", true),
    ("\u{345}", false),
    ("\u{301}", false),
    ("\u{93E}", false),
    ("1", false),
    ("\u{663}", false),
    ("\u{216B}", false),
    ("\u{BD}", false),
    ("_", false),
    ("-", false),
    ("\u{A0}", false),
    ("\u{2003}", false),
    ("\u{200B}", false),
    ("\u{2B0}", true),
    ("\u{1C5}", true),
    ("\u{AA}", true),
    ("\u{20AC}", false),
    ("\u{1F600}", false),
    ("\u{3000}", false),
    ("\u{FF21}", true),
    ("\u{F40}", true),
    ("\u{903}", false),
    ("\u{64E}", false),
    ("\u{20000}", true),
];

#[test]
fn nfc_agrees_with_the_reference_on_marks_hangul_and_singletons() {
    for (input, expected) in NFC_CASES {
        assert_eq!(nfc(input), expected, "NFC of {input:?}");
    }
}

#[test]
fn nfc_is_idempotent() {
    for (input, _) in NFC_CASES {
        let once = nfc(input).into_owned();
        assert_eq!(nfc(&once), once.as_str());
    }
}

#[test]
fn latin_text_is_not_copied() {
    let text = "Grüße aus Tübingen, 12,50 EUR - ok";
    assert!(matches!(nfc(text), std::borrow::Cow::Borrowed(_)));
    assert!(matches!(nfc(""), std::borrow::Cow::Borrowed(_)));
}

#[test]
fn letters_are_the_categories_l_and_nothing_else() {
    for (text, expected) in LETTERS {
        let c = text.chars().next().unwrap();
        assert_eq!(is_letter(c), expected, "{c:?} U+{:04X}", c as u32);
    }
}
