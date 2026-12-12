use azul_crypto::rng::{testing::SeqRng, OsRng};

use super::*;

#[test]
fn a_token_is_hex_of_the_asked_length_and_a_dead_source_is_a_failure() {
    let token = hex_token(&mut OsRng, 8).unwrap();
    assert_eq!(token.len(), 16);
    assert!(token.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_ne!(token, hex_token(&mut OsRng, 8).unwrap());
    assert_eq!(hex_token(&mut SeqRng::new(&[0xab, 0xcd]), 2).unwrap(), "abcd");
    let dead = hex_token(&mut SeqRng::new(&[1]), 4).unwrap_err();
    assert_eq!(dead.code, "entropy");
}
