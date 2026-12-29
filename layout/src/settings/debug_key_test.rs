use azul_css::env::{MapEnv, NoEnv};

use super::*;

const KEY: &str = "0123456789abcdef0123456789abcdef";

fn said(value: &str) -> DebugKey {
    DebugKey::from_lookup(&MapEnv::new().with(DEBUG_KEY_VAR, value))
}

#[test]
fn a_key_is_32_digits_and_nothing_else_is_taken_for_one() {
    assert_eq!(DebugKey::from_lookup(&NoEnv), DebugKey::NotGiven);
    assert_eq!(said(KEY), DebugKey::Given(Secret::parse(KEY).expect("a key")));
    // `AZ_DEBUG_KEY=$KEY` in a script whose KEY is empty: the script would send nothing and believe in a key
    for wrong in ["", " ", "1", "secret", &KEY[1..], &format!("{KEY}0"), &KEY.to_uppercase(), &format!("{}\n", &KEY[1..]), "0123456789abcdef0123456789abcde/"] {
        assert_eq!(said(wrong), DebugKey::Unusable, "{wrong:?}");
    }
}

#[test]
fn a_key_is_in_no_text_that_is_printed_about_it() {
    let key = said(KEY);
    assert_eq!(format!("{key:?}"), "Given(Secret(..))");
}

#[test]
fn a_secret_is_only_itself() {
    let key = Secret::parse(KEY).expect("a key");
    assert!(key.is(KEY) && key.digits() == KEY);
    for other in ["", "0123", &KEY[1..], &KEY.replace('f', "e"), &format!("{KEY}0")] {
        assert!(!key.is(other), "{other:?}");
    }
    assert_eq!(Secret::from_random([0xab; 16]).digits(), "ab".repeat(16));
}
