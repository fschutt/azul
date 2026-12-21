use super::*;

#[test]
fn the_capitals_of_a_word_are_told_apart() {
    for (word, cap) in [
        ("haus", Cap::None),
        ("Haus", Cap::Init),
        ("Äpfel", Cap::Init),
        ("HAUS", Cap::All),
        ("STRAßE", Cap::All),
        ("I", Cap::Init),
        ("Straße", Cap::Init),
        ("Aß", Cap::Init),
        ("aß", Cap::None),
        ("McDonald", Cap::Mixed),
        ("iPhone", Cap::Mixed),
        ("O'CONNOR", Cap::All),
        ("don't", Cap::None),
        ("", Cap::None),
    ] {
        assert_eq!(cap_of(word), cap, "{word}");
    }
}

#[test]
fn a_title_keeps_the_rest_of_the_word() {
    assert_eq!(title("über"), "Über");
    assert_eq!(title("iPhone"), "IPhone");
    assert_eq!(title("ß"), "ß");
    assert_eq!(title(""), "");
    assert_eq!(title_parts("d'angelo-meyer"), "D'Angelo-Meyer");
    assert_eq!(upper("straße"), "STRASSE");
}
