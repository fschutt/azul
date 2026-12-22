use super::*;

const NOW: u64 = 1_797_933_600;

fn placement() -> Placement {
    Placement {
        hold: "h_1".into(),
        spec: format!("sha384:{}", "0".repeat(96)),
        device: "d".repeat(64),
        node: "a".repeat(64),
        expires_at: NOW + VALID_S,
    }
}

#[test]
fn a_placement_reads_back_until_its_end_and_only_under_the_entrys_key() {
    let key = Key::generate().unwrap();
    let (text, signature) = placement().sign(&key, NOW).unwrap();
    assert_eq!(Placement::open(&text, &signature, &key.public(), NOW + VALID_S), Some(placement()));
    assert_eq!(Placement::open(&text, &signature, &key.public(), NOW + VALID_S + 1), None);
    assert_eq!(Placement::open(&text, &signature, &Key::generate().unwrap().public(), NOW), None);
    let to_me = text.replace(&"a".repeat(64), &"b".repeat(64));
    assert_eq!(Placement::open(&to_me, &signature, &key.public(), NOW), None);
}

#[test]
fn a_signed_text_that_is_no_placement_is_none() {
    let key = Key::generate().unwrap();
    let good = placement().text();
    for text in [
        String::new(),
        good.replace("placement 1", "placement 2"),
        good.replace("sha384:", "sha256:"),
        good.replace("hold=h_1\n", ""),
        format!("{good}more=1\n"),
        good.replace("expires=", "expires=0"),
        good.replace(&"d".repeat(64), "me"),
        "x".repeat(5000),
    ] {
        let signature = key.sign(DOMAIN, text.as_bytes(), NOW).unwrap();
        assert_eq!(Placement::open(&text, &signature, &key.public(), NOW), None, "{text}");
    }
}

#[test]
fn a_key_reads_back_from_its_file_and_shows_nothing_of_itself() {
    let key = Key::generate().unwrap();
    let again = Key::parse(&format!("{}\n", key.to_text())).unwrap();
    assert_eq!(again.public(), key.public());
    assert_eq!(format!("{key:?}"), "Key(<hidden>)");
    for bad in ["", "3", "3:", "3:xyz", "x:00", "99:00"] {
        let why = Key::parse(bad).unwrap_err();
        assert!(!why.contains("xyz"), "{why}");
    }
}
