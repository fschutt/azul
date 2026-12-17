use super::*;
use crate::fixtures::{keyset, keyset_v3, rng};

const META: &[u8] = b"format = 2\n";

#[test]
fn a_signature_holds_for_its_bytes_under_both_suites() {
    for keys in [keyset(), keyset_v3()] {
        let text = sign(META, &keys.owner, &mut rng()).unwrap();
        assert!(text.starts_with(HEADER));
        let sig = parse(&text).unwrap();
        assert_eq!(sig.suite, keys.owner.suite);
        assert_eq!(sig.publisher, keys.owner.publisher(), "the publisher id is the one of the owner key, so no proxy is pinned again");
        verify(META, &sig).unwrap();
        assert_eq!(verify(b"format = 3\n", &sig).unwrap_err().code, "sdt-reject-signature");
    }
}

#[test]
fn a_publisher_that_is_not_the_id_of_the_signer_is_refused() {
    let keys = keyset();
    let other = keyset_v3();
    let mut sig = parse(&sign(META, &keys.owner, &mut rng()).unwrap()).unwrap();
    sig.publisher = other.owner.publisher();
    assert_eq!(verify(META, &sig).unwrap_err().code, "sdt-reject-signature");
}

#[test]
fn a_signature_text_that_is_not_the_five_lines_is_refused() {
    let keys = keyset();
    let text = sign(META, &keys.owner, &mut rng()).unwrap();
    for (broken, part) in [
        (text.replace(HEADER, "azproxy-sdt-sig 2"), "does not start"),
        (text.trim_end().to_string(), "line break"),
        (format!("{text}extra\n"), "after the signature"),
        (text.replace("\nsuite ", "\nsuit "), "suite"),
        (text.replace("suite 1", "suite 9"), "none of the suites"),
        (text.replace("signature ", "signature 00"), "signature of sdt.sig"),
        (text.to_uppercase(), "does not start"),
    ] {
        let e = parse(&broken).unwrap_err();
        assert_eq!(e.code, "sdt-sig-format", "{broken}");
        assert!(e.detail.contains(part), "{part}: {e}");
    }
}
