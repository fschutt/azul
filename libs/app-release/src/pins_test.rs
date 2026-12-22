//! What a build may hold as its root keys.

use super::*;
use crate::testkit::Keys;

#[test]
fn a_pin_is_the_number_the_suite_and_the_hash_of_the_bundle() {
    let root = Keys::new(1);
    let pin = RootPin::of(1, &root.public());
    let text = pin.to_string();
    assert!(text.starts_with("1:3:") && text.len() == 4 + 96, "{text}");
    assert_eq!(RootPin::parse(&text), Ok(pin.clone()));
    assert!(pin.is(&root.public()));
    assert!(!pin.is(&Keys::new(2).public()));
    // the bytes of the key under another suite are another key
    assert!(!RootPin { suite: 4, ..pin }.is(&root.public()));
}

#[test]
fn a_text_that_is_no_pin_is_an_error_and_spoils_the_list() {
    let good = RootPin::of(1, &Keys::new(1).public()).to_string();
    let next = RootPin::of(2, &Keys::new(2).public()).to_string();
    let upper = good.to_uppercase();
    let short = &good[..good.len() - 2];
    let zero = good.replacen("1:3", "0:3", 1);
    for wrong in [
        "",
        "junk",
        "1:3",
        "RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3",
        short,
        &format!("{good}:"),
        &zero,
        &good.replacen("1:3", "1:0", 1),
    ] {
        assert!(RootPin::parse(wrong).is_err(), "{wrong:?}");
        assert!(
            Trust::parse(&format!("{good},{wrong}x"), 1).is_err(),
            "{wrong:?} beside a good one"
        );
    }
    assert!(upper == good || RootPin::parse(&upper).is_err());
    assert!(
        Trust::parse("", 1).is_err() && Trust::parse(" , \n", 1).is_err(),
        "an empty list is no trust"
    );
    assert!(Trust::parse(&format!("{good} {good}"), 1).is_err());
    let both = Trust::parse(&format!(" {good} ,\n{next}"), 7).unwrap();
    assert_eq!((both.pins().len(), both.key_floor()), (2, 7));
}
