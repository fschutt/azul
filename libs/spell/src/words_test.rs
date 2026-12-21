use super::*;

fn found(text: &str) -> Vec<&str> {
    words(text, WordOptions::default(), &[]).into_iter().map(|w| w.text).collect()
}

#[test]
fn a_text_is_cut_into_its_words() {
    assert_eq!(found("Das ist (k)ein „Haus“, oder?"), ["Das", "ist", "ein", "Haus", "oder"]);
    assert_eq!(found("don't – can’t 'quoted' Hans' Haus"), ["don't", "can’t", "quoted", "Hans", "Haus"]);
    assert_eq!(found("und/oder rot,gelb;blau"), ["und", "oder", "rot", "gelb", "blau"]);
    assert_eq!(found("Ende.Der nächste Satz"), ["Ende", "Der", "nächste", "Satz"]);
    assert_eq!(found("zwei\u{a0}Wörter\u{2009}hier\nneu"), ["zwei", "Wörter", "hier", "neu"]);
    assert_eq!(found("Mitarbeiter:innen Kolleg*innen"), ["Mitarbeiter", "innen", "Kolleg", "innen"]);
    assert_eq!(found("Haustu\u{308}r Sil\u{ad}be"), ["Haustu\u{308}r", "Sil\u{ad}be"]);
    assert!(found("").is_empty());
}

#[test]
fn ranges_are_places_in_the_text() {
    let text = "Äpfel, die (große) Straße – 3D-Modell";
    for w in words(text, WordOptions::default(), &[]) {
        assert_eq!(&text[w.range.clone()], w.text);
    }
    assert_eq!(found(text), ["Äpfel", "die", "große", "Straße", "Modell"]);
}

#[test]
fn hyphens_and_full_stops_beside_a_word_are_told() {
    let w = words("Haus- und E-Mail-Adresse usw. -tür", WordOptions::default(), &[]);
    let short: Vec<_> = w.iter().map(|w| (w.text, w.hyphen_before, w.hyphen_after, w.dot_after)).collect();
    assert_eq!(
        short,
        [
            ("Haus", false, true, false),
            ("und", false, false, false),
            ("E-Mail-Adresse", false, false, false),
            ("usw", false, false, true),
            ("tür", true, false, false),
        ]
    );
}

#[test]
fn numbers_letters_and_capitals_are_left_alone() {
    assert!(found("12 3,50 € 21st 1990er B28 4x4 a I z.B. d.h.").is_empty());
    assert!(found("GMBH AZWRITER ÄÖÜ").is_empty());
    assert_eq!(found("5-jähriges US-Exporte"), ["jähriges", "US-Exporte"]);
    let all = words("GMBH Haus", WordOptions { capitals: true }, &[]);
    assert_eq!(all.len(), 2);
}

#[test]
fn addresses_and_files_are_no_words() {
    for text in [
        "https://azlin.io/apps?x=1",
        "http://localhost:8080/a_b",
        "www.beispiel.example",
        "azlin.io",
        "(azul.rs/guide)",
        "name@beispiel.example",
        "mailto:name@beispiel.example,",
        "@name",
        "#thema",
        "bericht.pdf",
        "„bericht.docx“.",
        "/usr/local/bin",
        "~/Bilder",
        "./start",
        "libs/spell/src",
    ] {
        assert!(found(text).is_empty(), "{text}: {:?}", found(text));
    }
}

#[test]
fn code_is_no_text() {
    for text in ["snake_case", "std::fmt", "call()", "a->b", "x=y", "C:\\Bilder", "<div>", "{name}", "$HOME", "--verbose", "`cargo tset --lib`", "a `b c` `d`"] {
        assert!(found(text).is_empty(), "{text}: {:?}", found(text));
    }
    // emphasis is no code
    assert_eq!(found("_wichtig_ *sehr*"), ["wichtig", "sehr"]);
    // one backtick alone hides nothing
    assert_eq!(found("ein ` allein"), ["ein", "allein"]);
    assert!(is_camel("fileName") && is_camel("iPhone") && !is_camel("Haus") && !is_camel("HAus"));
}

#[test]
fn what_the_editor_names_is_skipped() {
    let text = "eins zwei drei vier";
    let cut = |skip: &[Range<usize>]| -> Vec<&str> {
        words(text, WordOptions::default(), skip).into_iter().map(|w| w.text).collect()
    };
    assert_eq!(cut(&[5..9]), ["eins", "drei", "vier"]);
    // half a word is enough, the order does not matter, one may lie in another, past the end is allowed
    assert_eq!(cut(&[16..999, 0..2]), ["zwei", "drei"]);
    assert_eq!(cut(&[0..14, 1..2]), ["vier"]);
    #[allow(clippy::reversed_empty_ranges)]
    let nothing = [4..4, 9..3];
    assert_eq!(cut(&nothing), ["eins", "zwei", "drei", "vier"]);
}

#[test]
fn other_scripts_are_left_alone() {
    assert!(found("Привет мир 你好 שלום ελληνικά").is_empty());
    assert_eq!(found("Привет Haus naïve"), ["Haus", "naïve"]);
}

#[test]
fn a_text_that_is_too_long_is_cut_at_a_letter() {
    let text = "ä".repeat(limits::PARAGRAPH_BYTES);
    assert!(words(&text, WordOptions::default(), &[]).is_empty());
    let text = "Wort ".repeat(limits::PARAGRAPH_BYTES / 5 + 9);
    let all = words(&text, WordOptions::default(), &[]);
    assert!(all.len() > limits::PARAGRAPH_BYTES / 5 - 2 && all.iter().all(|w| w.text == "Wort"));
    // no piece of text is slow: one long line of signs, of ticks, of hyphens
    crate::testkit::within(std::time::Duration::from_secs(20), || {
        for sign in ["`", "-", "'", "a-", "a'", "/", ".", "1-"] {
            let _ = words(&sign.repeat(200_000), WordOptions::default(), &[]);
        }
    });
}

#[test]
fn any_text_gives_ranges_that_fit() {
    let mut dice = crate::testkit::Dice(0x7e87);
    let signs: Vec<char> = "aäßAZ1 .-'’`/@:_#\u{308}\u{ad}\u{a0}你🙂\n".chars().collect();
    for _ in 0..5_000 {
        let text: String = (0..dice.roll(40)).map(|_| signs[dice.roll(signs.len())]).collect();
        let skip = [dice.roll(40)..dice.roll(40), dice.roll(40)..dice.roll(40)];
        let mut end = 0;
        for w in words(&text, WordOptions { capitals: true }, &skip) {
            assert_eq!(text.get(w.range.clone()), Some(w.text), "{text:?}");
            assert!(w.range.start >= end, "{text:?}");
            end = w.range.end;
        }
    }
}
