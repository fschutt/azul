use super::*;

#[test]
fn text_is_compared_in_plain_letters() {
    assert_eq!(
        plain("Bestätigen Sie:  Ihr KONTO!\nNoch heute"),
        " bestaetigen sie ihr konto . noch heute "
    );
    assert_eq!(
        plain("ge\u{200B}sperrt"),
        " gesperrt ",
        "an invisible letter does not hide a word"
    );
    assert_eq!(plain(""), "  ");
}

#[test]
fn requests_are_read_in_both_languages() {
    let what = |text: &str| asks(text);
    assert!(
        what("Bitte verifizieren Sie Ihr Konto").data && what("Please verify your account").data
    );
    assert!(
        what("Ihr Konto wird gesperrt").threat && what("Your account has been suspended").threat
    );
    assert!(what("innerhalb von 24 Stunden").hurry && what("within 24 hours").hurry);
    assert!(what("Die Zollgebühr ist offen").fee && what("a delivery fee is due").fee);
    assert!(what("Ich brauche Geschenkkarten").voucher && what("I need gift cards").voucher);
    assert!(what("Können Sie überweisen?").transfer && what("a wire transfer today").transfer);
    assert!(
        what("Unsere neue Bankverbindung").new_account && what("our new bank details").new_account
    );
    assert!(
        what("Rufen Sie uns an: 030 555 010 011").call
            && what("To cancel call +1 555 010 0199").call
    );
    assert!(!what("Rufen Sie uns an").call, "without a number");
    assert!(what("I recorded you with your webcam. Send bitcoin").blackmail);
    assert!(what("webcam, bitcoin: bc1qexample0example0example0example0").blackmail);
    assert!(
        !what("Bitcoin rises. We recorded our webcam test for you").blackmail,
        "a newsletter"
    );
    assert!(what("Ihr Passwort läuft heute ab").mailbox && what("Your mailbox is full").mailbox);
    assert!(
        what("Ein neues Dokument liegt bereit").document
            && what("You have a new voice message").document
    );
    assert!(what("Ihre Bestellung 12").order && what("Order Confirmation 12").order);
    assert_eq!(what("Viele Grüße, bis morgen"), Asks::default());
}

#[test]
fn a_warning_never_to_pass_the_code_on_is_no_request() {
    assert!(asks("Please send me the code.").code);
    assert!(asks("Nennen Sie uns den Code").code);
    for honest in [
        "We will never ask you: send us the code",
        "Do not share this code",
        "Don't share this code with anyone",
        "Nennen Sie den Code niemandem? Niemals: nennen Sie uns den Code",
        "Teilen Sie den Code nicht",
    ] {
        assert!(!asks(honest).code, "{honest}");
    }
    assert!(
        asks("This is not a test. Send me the code").code,
        "the sentence before says nothing about this one"
    );
}

#[test]
fn every_phrase_is_written_as_it_is_compared() {
    // a phrase with an umlaut, a sign or a capital could never be found
    for phrase in [
        DATA,
        THREAT,
        HURRY,
        FEE,
        VOUCHER,
        TRANSFER,
        NEW_ACCOUNT,
        CODE,
        CALL,
        MAILBOX,
        DOCUMENT,
        ORDER,
        PARCEL,
        MONEY_REQUEST,
        BUY,
        NEED,
        PAY_UP,
    ]
    .into_iter()
    .flatten()
    {
        assert_eq!(plain(phrase).trim(), *phrase);
    }
}

#[test]
fn a_word_about_money_is_no_request_for_it() {
    for request in [
        "Ich brauche Geschenkkarten",
        "Kannst du Gutscheine kaufen?",
        "I need gift cards",
        "Können Sie überweisen?",
        "Please make a wire transfer",
        "use my new bank account",
    ] {
        assert!(asks(request).asks_for_money, "{request}");
    }
    for word in [
        "Gutscheine für das Theater",
        "das Geld kam per Überweisung an, eine Überweisung reicht",
        "wir haben eine neue Bankverbindung",
        "Du kannst den Betrag überweisen, wenn du magst",
        "the bank transfer has arrived",
        "Thanks for the gift cards! They arrived. Do you need anything from town?",
        "Gutscheine für das Theater. Ich brauche nur deine Meinung",
        "Ich habe Geschenkkarten bekommen, danke",
    ] {
        assert!(!asks(word).asks_for_money, "{word}");
    }
}

#[test]
fn a_text_made_to_take_long_does_not() {
    let start = azul_storage::testing::Worked::new();
    for text in [
        "code an uns ".repeat(60_000) + " anyone",
        "ä".repeat(300_000),
        " . ".repeat(200_000),
        "send me the code ".repeat(40_000),
        "DE89 ".repeat(100_000),
        "1".repeat(700_000),
    ] {
        let _ = asks(&text);
    }
    assert!(
        start.elapsed().as_secs() < 8,
        "{:?} without optimisation",
        start.elapsed()
    );
}
