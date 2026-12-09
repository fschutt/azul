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
