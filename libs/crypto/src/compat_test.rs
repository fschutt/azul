//! The compatibility helpers.

use super::*;
use crate::vectors::with_prefix;

#[test]
fn pkce_matches_rfc_7636_appendix_b() {
    let kat = &with_prefix("pkce")[0];
    assert_eq!(pkce_s256_challenge(kat.text("verifier").unwrap()), kat.text("challenge").unwrap());
}

#[test]
fn base64url_has_no_padding_and_the_url_alphabet() {
    assert_eq!(base64url_nopad(b""), "");
    assert_eq!(base64url_nopad(b"f"), "Zg");
    assert_eq!(base64url_nopad(b"fo"), "Zm8");
    assert_eq!(base64url_nopad(b"foo"), "Zm9v");
    assert_eq!(base64url_nopad(&[0xfb, 0xff]), "-_8");
}

#[test]
fn the_ssh_names_map_to_compat_suites() {
    assert_eq!(SSH_KEX[0].0, "mlkem768x25519-sha256");
    for (name, suite) in SSH_KEX.iter() {
        assert!(suite.0 >= 0x8000, "{name}");
        assert!(crate::registry::suite(*suite).unwrap().compat);
    }
}

#[test]
fn an_ed25519_pair_from_a_seed_matches_rfc_8032_and_generation_draws_the_seed() {
    use crate::rng::testing::SeqRng;
    let kat = crate::vectors::all().into_iter().find(|k| k.name == "ed25519-rfc8032-7.1-1").unwrap();
    let seed: [u8; 32] = kat.bytes("secret").unwrap().try_into().unwrap();
    let pair = ed25519_from_seed(&seed);
    assert_eq!(pair.public().to_vec(), kat.bytes("public").unwrap());
    assert_eq!(*pair.seed(), seed);
    let drawn = ed25519_generate(&mut SeqRng::counting(5, 32)).unwrap();
    let expected: Vec<u8> = (5u8..37).collect();
    assert_eq!(drawn.seed().to_vec(), expected);
    assert_eq!(drawn.public(), ed25519_from_seed(&drawn.seed()).public());
    assert!(ed25519_generate(&mut SeqRng::counting(5, 31)).is_err());
    assert_eq!(format!("{pair:?}"), "Ed25519Pair(..)");
}
