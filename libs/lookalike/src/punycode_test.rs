use super::*;

#[test]
fn the_examples_of_the_rfc_and_of_the_street_go_both_ways() {
    for (letters, coded) in [
        // RFC 3492, 7.1 (A), (B), (L), (S)
        ("ليهمابتكلموشعربي؟", "egbpdaj6bu4bxfgehfvwxn"),
        ("他们为什么不说中文", "ihqwcrb4cv8a8dqg056pqjye"),
        ("3年b組金八先生", "3b-ww4c5e180e575a65lsy2b"),
        ("müller", "mller-kva"),
        ("pаypal", "pypal-4ve"),
        ("straße", "strae-oqa"),
    ] {
        assert_eq!(decode(coded).as_deref(), Some(letters));
        assert_eq!(encode(letters), coded);
    }
}

#[test]
fn broken_text_gives_nothing_and_never_ends_the_program() {
    for broken in [
        "",
        "-",
        "99999999",
        "a-\u{e4}",
        "aaaa-9999999999999999",
        "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz",
        "a b",
        "ab-!!",
    ] {
        let _ = decode(broken);
    }
    assert_eq!(decode(""), None);
    assert_eq!(decode("ab-!!"), None);
    assert_eq!(decode(&"a".repeat(64)), None, "longer than a label");
}
