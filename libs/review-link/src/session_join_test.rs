//! The six digits of two computers that have never met.

use super::*;
use crate::pairing::SeededEntropy;

fn numbers() -> (Number, Number) {
    let mut entropy = SeededEntropy(3);
    (new_number(&mut entropy).expect("bytes"), new_number(&mut entropy).expect("bytes"))
}

#[test]
fn both_sides_come_to_the_same_code_and_another_pair_to_another() {
    let (a, b) = numbers();
    assert_ne!(a, b);
    let code = code_of(&a, &b, "anna", "ben");
    assert_eq!(code, code_of(&a, &b, "anna", "ben"));
    assert!(code <= 999_999);
    // whoever sits between the two has a key of his own: his code is another one on each side
    let others = [code_of(&a, &b, "anna", "eve"), code_of(&a, &b, "eve", "ben"), code_of(&b, &a, "anna", "ben"), code_of(&a, &b, "ben", "anna")];
    assert!(others.iter().all(|o| *o != code), "{code} {others:?}");
}

#[test]
fn a_promise_binds_the_number_and_the_two_computers() {
    let (a, b) = numbers();
    let promise = promise_of(&a, "anna", "ben");
    assert!(keeps_promise(&promise, &a, "anna", "ben"));
    assert!(!keeps_promise(&promise, &b, "anna", "ben"), "another number");
    assert!(!keeps_promise(&promise, &a, "eve", "ben"));
    assert!(!keeps_promise(&promise, &a, "anna", "eve"));
    // the names cannot be shifted into each other
    assert_ne!(promise_of(&a, "ab", "c"), promise_of(&a, "a", "bc"));
}

#[test]
fn without_random_bytes_there_is_no_number() {
    struct Dry;
    impl Entropy for Dry {
        fn fill(&mut self, _: &mut [u8]) -> Result<(), EntropyError> {
            Err(EntropyError)
        }
    }
    assert!(new_number(&mut Dry).is_err());
}
