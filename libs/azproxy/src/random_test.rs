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

#[test]
fn a_key_is_32_bytes_of_letters_and_digits_and_each_letter_can_come() {
    let keys: Vec<String> = (0..200).map(|_| key_text(&mut OsRng).unwrap()).collect();
    assert!(keys.iter().all(|key| key.len() == 32 && key.bytes().all(|byte| byte.is_ascii_alphanumeric())));
    assert_ne!(keys[0], keys[1]);
    // 6400 draws: that one of 62 letters is missing has a chance of 1 in 10^43.
    assert!(LETTERS.iter().all(|letter| keys.iter().any(|key| key.as_bytes().contains(letter))));
    assert_eq!(key_text(&mut SeqRng::new(&[1])).unwrap_err().code, "entropy");
}
