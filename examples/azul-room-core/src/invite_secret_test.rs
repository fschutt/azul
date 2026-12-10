//! The invite secret of 260 bits (CRYPTO-D1-16): the new length is made and read, the old one is
//! still read and never made. Pure: nothing here needs more than `invite.rs`.

use super::*;

/// The vector of the old length that `crypto.rs` and the meet Worker pin.
const OLD_ROOM: &str = "a2h859hyqkfaa11nhzxfh3gd7f";
const OLD_SECRET: &str = "k7qz2m9x4c8v1b6n3r5t0w2y8p";
const OLD_INVITE_KEY: &str = "ccb342c6649ef79ce977c76bc83b944e778253cb1899167be279246c0f3774c1";

/// 52 bytes and the secret they make (computed with Python, not with this code).
fn bytes() -> [u8; SECRET_LEN] {
    let mut bytes = [0u8; SECRET_LEN];
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = ((i * i * 13 + i * 7 + 5) & 0xff) as u8;
    }
    bytes
}
const FROM_BYTES: &str = "5s7fhd3kx1zq9nvvn9qz1xk3dhf7s5bb5s7fhd3kx1zq9nvvn9qz";

#[test]
fn a_new_secret_has_more_than_256_bits() {
    assert_eq!(SECRET_LEN, 52);
    assert!(SECRET_LEN * 5 >= 256, "{} bits", SECRET_LEN * 5);
    assert_eq!(SECRET_LEN * 5, 260);
    assert_eq!(SECRET_LEN_V1 * 5, 130, "the old length, read only");
}

#[test]
fn both_lengths_are_secrets_and_nothing_between_is() {
    assert!(is_secret(&"k".repeat(SECRET_LEN)));
    assert!(is_secret(OLD_SECRET));
    for len in [0, 1, 25, 27, 40, 51, 53, 78] {
        assert!(!is_secret(&"k".repeat(len)), "{len} characters");
    }
    assert!(!is_secret(&"K".repeat(SECRET_LEN)), "lower case only");
    assert!(!is_secret(&format!("{}u", "k".repeat(SECRET_LEN - 1))), "u is not in the alphabet");
}

#[test]
fn fifty_two_bytes_make_the_secret_the_vector_names() {
    assert_eq!(secret_from(&bytes()), FROM_BYTES);
    assert!(is_secret(FROM_BYTES));
}

#[test]
fn each_of_the_260_low_bits_changes_exactly_one_character() {
    let zero = secret_from(&[0; SECRET_LEN]);
    let mut counted = 0;
    for at in 0..SECRET_LEN {
        for bit in 0..8 {
            let mut input = [0u8; SECRET_LEN];
            input[at] = 1 << bit;
            let made = secret_from(&input);
            let differing = made.chars().zip(zero.chars()).filter(|(a, b)| a != b).count();
            if bit < 5 {
                assert_eq!(differing, 1, "bit {bit} of byte {at}");
                counted += 1;
            } else {
                assert_eq!(differing, 0, "bit {bit} of byte {at} is not used");
            }
        }
    }
    assert_eq!(counted, 260);
}

#[test]
fn a_secret_from_the_system_is_new_every_time() {
    let one = new_secret().expect("a random source");
    let two = new_secret().expect("a random source");
    assert!(is_secret(&one) && is_secret(&two));
    assert_eq!(one.len(), SECRET_LEN);
    assert_ne!(one, two);
}

#[test]
fn the_invite_key_of_a_new_secret_is_made_as_the_old_one_was() {
    assert_eq!(invite_key(OLD_ROOM, OLD_SECRET).as_deref(), Some(OLD_INVITE_KEY), "an old link opens");
    let key = invite_key(OLD_ROOM, FROM_BYTES).expect("a key");
    assert_eq!(key.len(), 64);
    assert!(key.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_ne!(key, OLD_INVITE_KEY);
    assert_eq!(invite_key(OLD_ROOM, FROM_BYTES).as_deref(), Some(key.as_str()), "the same twice");
    assert_ne!(invite_key(&"0".repeat(26), FROM_BYTES).as_deref(), Some(key.as_str()), "bound to its room");
    // A secret that is the old one twice is another secret.
    let doubled = format!("{OLD_SECRET}{OLD_SECRET}");
    assert!(is_secret(&doubled));
    assert_ne!(invite_key(OLD_ROOM, &doubled), invite_key(OLD_ROOM, OLD_SECRET));
    assert_eq!(invite_key(OLD_ROOM, &FROM_BYTES[..51]), None);
}

#[test]
fn the_seed_of_the_signing_key_depends_on_every_character() {
    let base = sign_seed(OLD_ROOM, FROM_BYTES);
    for at in [0, 25, 26, 51] {
        let mut chars: Vec<char> = FROM_BYTES.chars().collect();
        chars[at] = if chars[at] == '0' { '1' } else { '0' };
        let other: String = chars.into_iter().collect();
        assert_ne!(sign_seed(OLD_ROOM, &other), base, "character {at}");
    }
}
