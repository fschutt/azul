//! The two statements of the root.

use super::*;
use crate::testkit::{release_key, root, statement, Keys, DAY, NOW};

#[test]
fn a_statement_is_read_back_from_its_text() {
    let made = statement(3, &root(), &release_key());
    let text = made.text();
    assert_eq!(text.lines().count(), 6);
    assert!(
        text.starts_with("azlin-release-key 1\nnumber 3\nissued "),
        "{}",
        &text[..60]
    );
    assert_eq!(KeyStatement::parse(&text), Ok(made));
    let step = RootStatement {
        number: 2,
        issued: NOW,
        before: root().public(),
        root: Keys::new(2).public(),
    };
    assert_eq!(RootStatement::parse(&step.text()), Ok(step));
}

#[test]
fn a_statement_that_says_nothing_is_none() {
    let good = statement(1, &root(), &release_key());
    for wrong in [
        KeyStatement {
            number: 0,
            ..good.clone()
        },
        KeyStatement {
            until: good.issued,
            ..good.clone()
        },
        KeyStatement {
            key: root().public(),
            ..good.clone()
        },
    ] {
        assert_eq!(
            KeyStatement::parse(&wrong.text()).unwrap_err().why,
            Why::Unreadable
        );
    }
    let text = good.text();
    for wrong in [
        text.replacen("number", "numbers", 1),
        text.replacen("root 3 ", "root 03 ", 1),
        text.replacen("key 3 ", "key 1 ", 1),
        text.replacen("key 3 ", "key 5 ", 1),
        text.replacen("root 3 ", "root 3  ", 1),
        format!("{text}key 3 00\n"),
        text[..text.len() - 3].to_string() + "\n",
        text.to_uppercase(),
    ] {
        assert_eq!(
            KeyStatement::parse(&wrong).unwrap_err().why,
            Why::Unreadable,
            "{}",
            &wrong[..80]
        );
    }
    assert_eq!(
        KeyStatement::parse(&text.replacen("key 3 ", "key 900 ", 1))
            .unwrap_err()
            .why,
        Why::Newer,
        "a suite of a later build"
    );
    assert_eq!(
        KeyStatement::parse(&text.replacen("azlin-release-key 1", "azlin-release-key 2", 1))
            .unwrap_err()
            .why,
        Why::Newer
    );
    // one kind does not pass for the other
    assert!(RootStatement::parse(&text).is_err());
    let step = RootStatement {
        number: 1,
        issued: NOW,
        before: root().public(),
        root: Keys::new(2).public(),
    };
    assert!(
        RootStatement::parse(&step.text()).is_err(),
        "the first root follows none"
    );
    let step = RootStatement {
        number: 2,
        issued: NOW,
        before: root().public(),
        root: root().public(),
    };
    assert!(
        RootStatement::parse(&step.text()).is_err(),
        "a root does not follow itself"
    );
}

#[test]
fn both_halves_of_a_signature_have_to_be_good() {
    let (key, text) = (release_key(), "azlin-app-list 1\n");
    let good = key.sign(text);
    check_signature(&key.public(), "list", text, &good).unwrap();
    let refused = |signature: &str, text: &str| {
        check_signature(&key.public(), "list", text, signature)
            .unwrap_err()
            .why
    };
    assert_eq!(
        refused(&good, "azlin-app-list 1\n\n"),
        Why::Unsigned,
        "another text"
    );
    assert_eq!(
        refused(&Keys::new(2).sign(text), text),
        Why::Unsigned,
        "another key"
    );
    assert_eq!(
        refused(&key.sign_as("azlin-other v1", text), text),
        Why::Unsigned,
        "another domain"
    );
    assert_eq!(refused("", text), Why::Unsigned);
    assert_eq!(refused(&good.to_uppercase(), text), Why::Unsigned);
    assert_eq!(refused(&good[..good.len() - 2], text), Why::Unsigned);

    // one flipped bit in the Ed25519 half, then in the ML-DSA half
    let bytes = text::from_hex(&good).unwrap();
    let set = SigSet::from_bytes(&bytes, &Policy::strongest().limits).unwrap();
    assert_eq!(set.records.len(), 2);
    for half in 0..2 {
        let mut broken = set.clone();
        broken.records[half].bytes[5] ^= 1;
        assert_eq!(
            refused(&text::hex(&broken.to_bytes()), text),
            Why::Unsigned,
            "half {half} is wrong"
        );
        // and one half alone is no signature
        let mut alone = set.clone();
        alone.records.remove(half);
        assert_eq!(
            refused(&text::hex(&alone.to_bytes()), text),
            Why::Unsigned,
            "half {half} is missing"
        );
        // nor is the half of somebody else
        let mut mixed = set.clone();
        let other = SigSet::from_bytes(
            &text::from_hex(&Keys::new(2).sign(text)).unwrap(),
            &Policy::strongest().limits,
        )
        .unwrap();
        mixed.records[half] = other.records[half].clone();
        assert_eq!(
            refused(&text::hex(&mixed.to_bytes()), text),
            Why::Unsigned,
            "half {half} is of another key"
        );
    }
}

#[test]
fn a_date_in_the_future_is_a_wrong_clock() {
    assert!(check_issued("list", NOW + AHEAD_SECONDS, NOW).is_ok());
    assert_eq!(
        check_issued("list", NOW + AHEAD_SECONDS + 1, NOW)
            .unwrap_err()
            .why,
        Why::Clock
    );
    assert!(check_issued("list", NOW - 900 * DAY, NOW).is_ok());
}
