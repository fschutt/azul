use azlin_keys::SeededEntropy;

use super::*;

#[test]
fn only_the_key_of_the_link_opens_its_texts() {
    let mut entropy = SeededEntropy::from_u64(1);
    let (key, other) = ([1; 32], [2; 32]);
    let title = seal_title(&key, "Offer for Müller", &mut entropy).unwrap();
    let message = seal_message(&key, "Hello,\r\nplease look at page 2.", &mut entropy).unwrap();
    assert_eq!(
        open_title(&key, &title).as_deref(),
        Some("Offer for Müller")
    );
    assert_eq!(
        open_message(&key, &message).as_deref(),
        Some("Hello,\nplease look at page 2.")
    );
    assert_eq!(
        (open_title(&other, &title), open_message(&other, &message)),
        (None, None)
    );

    // The storage cannot show the message where the title belongs.
    let swapped =
        SealedTitle::new(seal(&MESSAGE, &key, "a", TITLE_MOST, &mut entropy).unwrap()).unwrap();
    assert_eq!(open_title(&key, &swapped), None);

    let sealed = seal_title(&key, "Offer for Müller", &mut entropy).unwrap();
    assert_ne!(sealed, title, "two links with one title do not look alike");
    for at in 0..sealed.as_bytes().len() {
        let mut changed = sealed.as_bytes().to_vec();
        changed[at] ^= 1;
        assert_eq!(
            open_title(&key, &SealedTitle::new(changed).unwrap()),
            None,
            "byte {at}"
        );
    }
    assert_eq!(open_title(&key, &SealedTitle::new(vec![7]).unwrap()), None);
}

/// Whoever made the link wrote the text. It is shown as one line, and shows itself as it is.
#[test]
fn a_text_does_not_look_like_another_one() {
    let mut entropy = SeededEntropy::from_u64(2);
    let key = [1; 32];
    for (written, shown) in [
        ("a\nb\tc", Some("a b c")),
        ("in\u{202e}voice", Some("invoice")),
        ("Offer\u{2028}Paid\u{2029}", Some("Offer Paid")),
        ("Off\u{e0061}er", Some("Offer")),
        ("  \u{200b} ", None),
        ("", None),
    ] {
        let title = seal_title(&key, written, &mut entropy).unwrap();
        assert_eq!(open_title(&key, &title).as_deref(), shown, "{written:?}");
    }
    let message = seal_message(&key, "a\n\u{7}b\u{202e}c\u{2028}d\n", &mut entropy).unwrap();
    assert_eq!(open_message(&key, &message).as_deref(), Some("a\n bc\nd"));
}

#[test]
fn the_longest_text_fits_and_one_byte_more_does_not() {
    let mut entropy = SeededEntropy::from_u64(3);
    let key = [1; 32];
    assert!(seal_title(&key, &"x".repeat(TITLE_MOST), &mut entropy).is_ok());
    assert_eq!(
        seal_title(&key, &"x".repeat(TITLE_MOST + 1), &mut entropy),
        Err(NoText::TooLong)
    );
    assert!(seal_message(&key, &"x".repeat(MESSAGE_MOST), &mut entropy).is_ok());
    assert_eq!(
        seal_message(&key, &"x".repeat(MESSAGE_MOST + 1), &mut entropy),
        Err(NoText::TooLong)
    );
}
