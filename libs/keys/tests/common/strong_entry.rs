//! What other devices, servers and persons hand to the strong lane: envelopes, public keys, shares, the paper code and
//! the cards of the contacts. The fuzz targets `envelope_decode` and `contact_text` call these functions with arbitrary
//! bytes, and `tests/fuzz_inputs.rs` calls them with some thousand fixed ones: a panic is a failed test here and stops a
//! program there. The file names only `azlin_keys`, `azul_crypto` and std, because the fuzz targets include it by
//! `#[path]`.
//!
//! What a reader accepts has one form: written again, it is the same bytes. A second form of one envelope would be a second
//! envelope for whoever compares them.

use azlin_keys::strong::recovery::{ContactShare, StrongCode};
use azlin_keys::strong::{StrongEnvelope, StrongPublic};
use azul_crypto::policy::Policy;

/// The readers of bytes.
pub fn strong_bytes_entry(data: &[u8]) {
    if let Ok(envelope) = StrongEnvelope::from_bytes(&Policy::strongest(), data) {
        assert!(envelope.to_bytes() == data, "an envelope with two forms");
        assert!(envelope.header().is_ok() && envelope.rcpt().is_ok(), "the head was read before");
    }
    if let Ok(public) = StrongPublic::from_bytes(data) {
        assert!(public.to_bytes() == data, "a public key with two forms");
    }
    if let Ok(share) = ContactShare::from_bytes(data) {
        assert!(share.to_bytes().as_slice() == data, "a share with two forms");
    }
}

/// The readers of what a person types. She may leave out hyphens and write small letters, so the text can have another form
/// than the printed one. It is still the same code.
pub fn way_text_entry(data: &[u8]) {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    if let Ok(code) = StrongCode::parse(text) {
        let printed = StrongCode::parse(&code.to_text()).expect("the printed code reads");
        assert!(printed.ct_eq(&code), "the printed code is another one");
    }
    if let Ok(share) = ContactShare::from_card(text) {
        let printed = ContactShare::from_card(&share.to_card()).expect("the printed card reads");
        assert!(printed.to_bytes() == share.to_bytes(), "the printed card is another one");
    }
}
