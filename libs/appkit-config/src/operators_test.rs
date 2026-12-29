use azul_crypto::{
    rng::OsRng,
    sig::{sig_keygen, SigningKeys},
};

use super::*;

/// A public key of suite 3 with one byte all over: nothing is signed with it.
const PRICE_KEY: [u8; 32 + 2592] = [7; 32 + 2592];

fn keys() -> SigningKeys {
    sig_keygen(SUITE_STRONG_1024, &mut OsRng).unwrap().1
}

fn body(name: &str, serial: u64) -> CardBody {
    CardBody {
        name: name.to_string(),
        token_server: "https://token.nordlicht.example".to_string(),
        hosts: vec![".s3.nordlicht.example".to_string()],
        contact: "support@nordlicht.example".to_string(),
        serial,
        test: false,
        price_keys: vec![PriceKeyText {
            generation: 1,
            suite: 3,
            key: STANDARD.encode(PRICE_KEY),
        }],
    }
}

fn card(keys: &SigningKeys, name: &str, serial: u64) -> Operator {
    Operator::read(&sign_card(keys, &body(name, serial), &mut OsRng).unwrap()).unwrap()
}

/// The card's outer JSON with one field changed.
fn with_field(text: &str, field: &str, value: serde_json::Value) -> String {
    let mut json: serde_json::Value = serde_json::from_str(text).unwrap();
    json[field] = value;
    json.to_string()
}

#[test]
fn a_card_is_read_as_it_was_signed() {
    let keys = keys();
    let nord = card(&keys, "Nordlicht Storage", 3);
    assert_eq!(nord.name(), "Nordlicht Storage");
    assert_eq!(nord.token_server(), "https://token.nordlicht.example");
    assert_eq!(nord.contact(), "support@nordlicht.example");
    assert_eq!(nord.serial(), 3);
    assert!(!nord.is_test());
    assert!(is_operator_id(nord.id()));
    assert_eq!(
        nord.trust().price_keys(),
        &[PriceKey::read(1, &STANDARD.encode(PRICE_KEY)).unwrap()]
    );
    assert!(nord
        .trust()
        .admits("https://b1.s3.nordlicht.example/d-1")
        .is_ok());
    assert!(nord.text().len() < MAX_CARD_BYTES);
    // The id is the key's: another card of the same operator has it, another operator has not.
    assert_eq!(card(&keys, "Nordlicht Storage", 4).id(), nord.id());
    assert_ne!(
        card(&super::operators_test::keys(), "Nordlicht Storage", 3).id(),
        nord.id()
    );
    let short = nord.fingerprint();
    assert_eq!(short.len(), 24);
    assert_eq!(short.replace('-', "").to_lowercase(), nord.id()[..20]);
}

#[test]
fn a_card_with_a_changed_byte_or_another_key_is_no_card_of_the_operator() {
    let ours = keys();
    let text = sign_card(&ours, &body("Nordlicht", 3), &mut OsRng).unwrap();
    let theirs = sign_card(&keys(), &body("Nordlicht", 3), &mut OsRng).unwrap();
    // Another address under the old signature.
    let mut moved = body("Nordlicht", 3);
    moved.token_server = "https://token.evil.example".to_string();
    let moved = STANDARD.encode(serde_json::to_vec(&moved).unwrap());
    assert_eq!(
        Operator::read(&with_field(&text, "body", moved.into())),
        Err(CardError::BadSignature)
    );
    // The signature or the key of another operator.
    let other: serde_json::Value = serde_json::from_str(&theirs).unwrap();
    for field in ["signature", "keys"] {
        assert_eq!(
            Operator::read(&with_field(&text, field, other[field].clone())),
            Err(CardError::BadSignature),
            "{field}"
        );
    }
    // A signature for another purpose.
    let set = sig::sign(
        &policy(),
        &ours,
        "something-else",
        &serde_json::to_vec(&body("Nordlicht", 3)).unwrap(),
        &mut OsRng,
    );
    let wrong_domain = with_field(
        &text,
        "signature",
        STANDARD.encode(set.unwrap().to_bytes()).into(),
    );
    assert_eq!(Operator::read(&wrong_domain), Err(CardError::BadSignature));
}

#[test]
fn a_text_that_is_no_card_is_refused_without_a_panic() {
    let text = sign_card(&keys(), &body("Nordlicht", 3), &mut OsRng).unwrap();
    let long = "x".repeat(MAX_CARD_BYTES + 1);
    for bad in [
        "",
        "{}",
        "null",
        "[]",
        "azlin-operator:x",
        &text[..text.len() / 2],
        &long,
    ] {
        assert!(
            matches!(Operator::read(bad), Err(CardError::NotACard(_))),
            "{:?}",
            bad.get(..20)
        );
    }
    for (field, value) in [
        ("format", "azlin.other".into()),
        ("body", "%%".into()),
        (
            "body",
            STANDARD.encode(vec![b' '; MAX_BODY_BYTES + 1]).into(),
        ),
        ("keys", STANDARD.encode([1u8; 32]).into()),
        ("signature", "AAAA".into()),
    ] {
        let changed: serde_json::Value = value;
        assert!(
            matches!(
                Operator::read(&with_field(&text, field, changed)),
                Err(CardError::NotACard(_))
            ),
            "{field}"
        );
    }
    assert_eq!(
        Operator::read(&with_field(&text, "version", 2.into())),
        Err(CardError::TooNew)
    );
    assert_eq!(
        Operator::read(&with_field(&text, "suite", 1.into())),
        Err(CardError::TooNew)
    );
}

#[test]
fn a_signed_card_still_may_not_say_everything() {
    let keys = keys();
    let sign = |change: &dyn Fn(&mut CardBody)| {
        let mut body = body("Nordlicht", 3);
        change(&mut body);
        sign_card(&keys, &body, &mut OsRng)
    };
    assert!(sign(&|_| ()).is_ok());
    let refused: [&dyn Fn(&mut CardBody); 11] = [
        &|b| b.token_server = "http://token.nordlicht.example".into(),
        &|b| b.token_server = "https://token.azlin.io".into(),
        &|b| b.token_server = "https://127.0.0.1:8081".into(),
        &|b| b.hosts = vec![".azlin.io".into()],
        &|b| b.hosts = vec![".example".into()],
        &|b| b.serial = 0,
        &|b| b.serial = MAX_SERIAL + 1,
        &|b| b.contact = "a\nb".into(),
        &|b| b.price_keys.push(b.price_keys[0].clone()),
        // the Ed25519 half alone, which a quantum computer can forge
        &|b| b.price_keys[0].key = STANDARD.encode([7u8; 32]),
        &|b| b.test = true,
    ];
    for (at, change) in refused.into_iter().enumerate() {
        assert!(
            matches!(sign(change), Err(CardError::Refused(_))),
            "case {at}"
        );
    }
    // A key of a kind this build does not know is passed over, so a later kind can stand beside it.
    let later = sign(&|b| {
        b.price_keys.push(PriceKeyText {
            generation: 2,
            suite: 9,
            key: "x".into(),
        })
    });
    assert_eq!(
        Operator::read(&later.unwrap())
            .unwrap()
            .trust()
            .price_keys()
            .len(),
        1
    );
}

/// The largest card an operator can write is one that an app reads: as many price keys and hosts as it may name.
#[test]
fn a_card_with_everything_in_it_is_short_enough() {
    let keys = keys();
    let mut full = body(&"N".repeat(MAX_NAME_CHARS), 3);
    full.contact = "c".repeat(MAX_CONTACT_BYTES);
    full.hosts = (0..16)
        .map(|at| format!(".{}.nordlicht{at}.example", "s".repeat(63)))
        .collect();
    let one = full.price_keys[0].clone();
    full.price_keys = (0..MAX_PRICE_KEYS)
        .map(|at| PriceKeyText {
            generation: at as u32,
            ..one.clone()
        })
        .collect();
    let read = Operator::read(&sign_card(&keys, &full, &mut OsRng).unwrap()).unwrap();
    assert_eq!(read.trust().price_keys().len(), MAX_PRICE_KEYS);
    full.price_keys.push(one);
    assert!(sign_card(&keys, &full, &mut OsRng).is_err());
}

#[test]
fn a_name_that_reads_like_azlin_is_refused_however_it_is_spelled() {
    for name in [
        "Azlin",
        "AZLIN Storage",
        "A z l i n",
        "Azl1n",
        "Äzlín",
        "Ａｚｌｉｎ",
        "My-Azlin",
        "AzIin",
        "Az|in",
    ] {
        let made = sign_card(&keys(), &body(name, 1), &mut OsRng);
        assert!(
            matches!(
                made,
                Err(CardError::ReadsLikeAzlin(_) | CardError::Refused(_))
            ),
            "{name}: {made:?}"
        );
    }
    // One letter of another alphabet in a Latin name.
    assert!(matches!(check_name("Аzlin"), Err(CardError::Refused(_))));
    for name in [
        "",
        "x",
        " Nord",
        "Nord\u{200b}licht",
        "Nord\u{202e}thcil",
        "12",
        "a\nb",
        &"n".repeat(MAX_NAME_CHARS + 1),
    ] {
        assert!(
            matches!(check_name(name), Err(CardError::Refused(_))),
            "{name:?}"
        );
    }
    for name in [
        "Nordlicht Storage",
        "Müller & Söhne",
        "Хранилище",
        "倉庫",
        "O'Neill Data",
        "3-2-1 Backup",
    ] {
        assert_eq!(check_name(name), Ok(()), "{name}");
    }
}

#[test]
fn an_operator_never_takes_the_place_of_another() {
    let (ours, theirs) = (keys(), keys());
    let nord = card(&ours, "Nordlicht", 3);
    let pins = Pins {
        version: 1,
        pins: vec![Pin::of(&nord)],
    };
    assert_eq!(judge(&nord, &pins), Ok(Adding::Same));
    assert_eq!(
        judge(&card(&ours, "Nordlicht", 4), &pins),
        Ok(Adding::Newer)
    );
    assert_eq!(
        judge(&card(&ours, "Nordlicht", 2), &pins),
        Err(CardError::Older {
            have: 3,
            offered: 2
        })
    );
    assert_eq!(judge(&card(&theirs, "Südwind", 1), &pins), Ok(Adding::New));
    for name in [
        "Nordlicht",
        "NORDLICHT",
        "Nord Licht",
        "Nordl1cht",
        "Nórdlicht",
    ] {
        assert!(
            matches!(
                judge(&card(&theirs, name, 9), &pins),
                Err(CardError::NameTaken { .. })
            ),
            "{name}"
        );
    }
    // A newer card of a known operator may not take the name of another one either.
    let both = Pins {
        version: 1,
        pins: vec![Pin::of(&nord), Pin::of(&card(&theirs, "Südwind", 1))],
    };
    assert!(matches!(
        judge(&card(&theirs, "Nordlicht", 2), &both),
        Err(CardError::NameTaken { .. })
    ));
}

#[test]
fn the_pins_of_a_full_list_fit_one_keyring_entry_and_a_damaged_list_is_no_empty_one() {
    let pin = |n: usize| Pin {
        id: format!("{n:064x}"),
        serial: MAX_SERIAL,
        name: "倉".repeat(MAX_NAME_BYTES / 3),
        test: true,
        card: "f".repeat(MARK_HEX),
    };
    let full = Pins {
        version: 1,
        pins: (0..MAX_OPERATORS).map(pin).collect(),
    };
    let text = full.text();
    // What Windows keeps of one entry.
    assert!(text.len() <= 2560, "{}", text.len());
    assert_eq!(Pins::read(Some(&text)), Ok(full.clone()));
    assert_eq!(
        judge(&card(&keys(), "Nordlicht", 1), &full),
        Err(CardError::Full)
    );
    assert_eq!(
        Pins::read(None),
        Ok(Pins {
            version: 1,
            pins: Vec::new()
        })
    );
    let mut twice = full.clone();
    twice.pins[1] = twice.pins[0].clone();
    let mut no_id = full.clone();
    no_id.pins[0].id = "x".into();
    let mut too_many = full.clone();
    too_many.pins.push(pin(99));
    for bad in [
        "",
        "{}",
        "[]",
        &twice.text(),
        &no_id.text(),
        &too_many.text(),
        r#"{"version":2,"pins":[]}"#,
    ] {
        assert!(Pins::read(Some(bad)).is_err(), "{:?}", bad.get(..30));
    }
}

#[test]
fn a_link_names_the_server_and_the_one_operator_that_may_answer() {
    let nord = card(&keys(), "Nordlicht", 1);
    let link = OperatorLink::read(&nord.link()).unwrap();
    assert_eq!(link.token_server, nord.token_server());
    assert_eq!(link.id, nord.id());
    assert_eq!(link.take(nord.text()), Ok(nord.clone()));
    let stranger = card(&keys(), "Nordlicht", 1);
    assert!(matches!(
        link.take(stranger.text()),
        Err(CardError::AnotherOperator { .. })
    ));

    let id = nord.id();
    let test = OperatorLink::read(&format!("{LINK_PREFIX}127.0.0.1:8081#{id}")).unwrap();
    assert_eq!(test.token_server, "http://127.0.0.1:8081");
    for bad in [
        String::new(),
        id.to_string(),
        format!("https://token.nordlicht.example#{id}"),
        format!("{LINK_PREFIX}token.nordlicht.example"),
        format!("{LINK_PREFIX}token.nordlicht.example#{}", &id[1..]),
        format!("{LINK_PREFIX}token.nordlicht.example/x#{id}"),
        format!("{LINK_PREFIX}ann@token.nordlicht.example#{id}"),
        format!("{LINK_PREFIX}token.azlin.io#{id}"),
        format!("{LINK_PREFIX}192.168.0.4#{id}"),
        format!("{LINK_PREFIX}#{id}"),
    ] {
        assert!(OperatorLink::read(&bad).is_err(), "{bad}");
    }
}

#[test]
fn the_test_cluster_is_made_for_this_computer_only() {
    let text = test_cluster_card("http://127.0.0.1:8081/", &mut OsRng).unwrap();
    let test = Operator::read(&text).unwrap();
    assert!(test.is_test());
    assert_eq!(
        (test.name(), test.token_server()),
        (TEST_CLUSTER, "http://127.0.0.1:8081")
    );
    assert!(test.trust().price_keys().is_empty());
    for server in [
        "https://token.nordlicht.example",
        "http://192.168.0.4:8081",
        "https://token.azlin.io",
        "",
    ] {
        assert!(test_cluster_card(server, &mut OsRng).is_err(), "{server}");
    }
}

/// The names the reviewer got through: a stroke that is a letter to a computer, letters of rarer alphabets, and one that
/// shows nothing at all.
#[test]
fn a_name_that_only_a_computer_can_tell_apart_is_refused() {
    let named = |name: &str| check_name(name);
    for name in [
        "Az\u{1C0}in",
        "\u{13AA}zlin",
        "\u{251}zlin",
        "A\u{1160}zlin",
        "Nordlicht\u{1160}",
        "Nord\u{3164}licht",
        "\u{115F}\u{1160}\u{3164}",
        "\u{A4D0}ord",
        "Nordl\u{456}cht",
        "Az\u{4E28}in",
        "Nord\u{4E28}icht",
        "Az\u{661}in",
        "Az\u{196}in",
        "Nord \u{2460}",
        "\u{1D40D}ordlicht",
        "\u{FF2E}ordlicht",
    ] {
        assert!(named(name).is_err(), "{name:?}");
    }
    for name in [
        "Nordlicht",
        "Süd & Co. 24",
        "Møller Łódź",
        "Straße 9",
        "Žižkov",
        "Север",
        "Βορράς",
        "さくら Cloud",
        "北京云 1",
        "서울 저장소",
        "ストレージ",
    ] {
        assert_eq!(named(name), Ok(()), "{name:?}");
    }
}

#[test]
fn another_card_under_the_same_number_is_not_the_card_that_was_confirmed() {
    let ours = keys();
    let nord = card(&ours, "Nordlicht", 3);
    let pins = Pins {
        version: 1,
        pins: vec![Pin::of(&nord)],
    };
    // Signed once more, word for word: the signature is another one, the card is the same.
    let again = card(&ours, "Nordlicht", 3);
    assert_eq!(judge(&again, &pins), Ok(Adding::Same));
    let body = CardBody {
        name: "Nordlicht".into(),
        token_server: "https://other.nord.example".into(),
        hosts: Vec::new(),
        contact: String::new(),
        serial: 3,
        test: false,
        price_keys: Vec::new(),
    };
    let moved = Operator::read(&sign_card(&ours, &body, &mut OsRng).unwrap()).unwrap();
    assert_ne!(moved.mark(), nord.mark());
    assert_ne!(Pin::of(&moved), Pin::of(&nord));
    assert_eq!(judge(&moved, &pins), Err(CardError::SameNumber(3)));
}

#[test]
fn a_link_is_written_from_what_was_read_and_holds_nothing_for_a_shell() {
    let id = "a".repeat(64);
    let link = OperatorLink::read(&format!(" {LINK_PREFIX}Token.Nord.Example:8443#{id} ")).unwrap();
    assert_eq!(OperatorLink::read(&link.text()).unwrap(), link);
    for host in [
        "[::1]';echo${IFS}x;'",
        "nord.example';x;'",
        "$(x).example",
        "nord.example`x`",
        "a b.example",
    ] {
        assert!(
            OperatorLink::read(&format!("{LINK_PREFIX}{host}#{id}")).is_err(),
            "{host}"
        );
    }
    let here = OperatorLink::read(&format!("{LINK_PREFIX}[::1]:8081#{id}")).unwrap();
    assert_eq!(here.text(), format!("{LINK_PREFIX}[::1]:8081#{id}"));
}
