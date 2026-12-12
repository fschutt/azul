//! A room's invite secret and the invite key it derives (CRYPTO.md section 4), and nothing else:
//! the part of AzMeet's crypto an app that makes meeting links of its own needs. AzCalendar
//! includes this file (`#[path]`, as it includes `rooms.rs`): it mints a room id and an invite
//! secret for an event, registers the room with the invite key, and keeps the link with the
//! secret as its fragment, so the meeting is end-to-end encrypted like one AzMeet made.
//! `crypto::Invite` derives its signing key here, so the two never differ. Pure: `azlin-crypto`, no
//! azul types.
//!
//! The invite key is an Ed25519 key that everyone with the link derives. The service checks the
//! proof it signs (Cloudflare WebCrypto has no ML-DSA), and so does every device. It proves that a
//! device holds the link's secret, and nothing more. A new secret is 52 characters, 260 bits
//! (CRYPTO.md section 12): Grover halves it to 130 bits of work that cannot be run in parallel. A
//! link made before has 26 characters, 130 bits. It still opens, and it is never made again.

use azul_crypto::compat::{ed25519_from_seed, hkdf_sha256};
use azul_crypto::rng::{OsRng, Rng};

/// The HKDF salt of everything derived from an invite secret.
pub const INVITE_SALT: &[u8] = b"azmeet/v1/invite";
/// The alphabet of room ids and invite secrets (lower-case Crockford base32).
pub const SECRET_ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";
/// The characters of a new invite secret (260 random bits).
pub const SECRET_LEN: usize = 52;
/// The characters of an invite secret made before (130 random bits): read, never made.
pub const SECRET_LEN_V1: usize = 26;

/// Whether `secret` is an invite secret: 52 characters of the alphabet, or 26 of a link made
/// before.
#[must_use]
pub fn is_secret(secret: &str) -> bool {
    (secret.len() == SECRET_LEN || secret.len() == SECRET_LEN_V1)
        && secret.bytes().all(|b| SECRET_ALPHABET.contains(&b))
}

/// The seed of the invite's signing key for room `room`: HKDF-SHA256 of the secret, salt
/// [`INVITE_SALT`], info `sign\n<room>`. The caller wipes it.
#[must_use]
pub fn sign_seed(room: &str, secret: &str) -> [u8; 32] {
    let mut seed = [0u8; 32];
    hkdf_sha256(INVITE_SALT, secret.as_bytes(), format!("sign\n{room}").as_bytes(), &mut seed)
        .expect("HKDF-SHA256 gives 32 bytes");
    seed
}

/// The invite key (the Ed25519 public key, hex) the room `room` is registered with when its link
/// carries `secret`; `None` for a secret that is none.
#[must_use]
pub fn invite_key(room: &str, secret: &str) -> Option<String> {
    if !is_secret(secret) {
        return None;
    }
    let mut seed = sign_seed(room, secret);
    let key = ed25519_from_seed(&seed);
    seed.fill(0);
    Some(key.public().iter().map(|b| format!("{b:02x}")).collect())
}

/// The invite secret `bytes` make: one character of the alphabet for the five low bits of each
/// byte, so 260 bits when the bytes are random.
#[must_use]
pub fn secret_from(bytes: &[u8; SECRET_LEN]) -> String {
    bytes.iter().map(|b| char::from(SECRET_ALPHABET[usize::from(b & 31)])).collect()
}

/// A new invite secret of 260 random bits, from the operating system's random source. `None`
/// when the source fails: no link is made then.
#[must_use]
pub fn new_secret() -> Option<String> {
    let mut bytes = [0u8; SECRET_LEN];
    let drawn = OsRng.fill(&mut bytes).is_ok();
    let secret = drawn.then(|| secret_from(&bytes));
    bytes.fill(0);
    secret
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The vector `crypto.rs` and the meet Worker's suite pin (computed with node:crypto).
    const ROOM: &str = "a2h859hyqkfaa11nhzxfh3gd7f";
    const SECRET: &str = "k7qz2m9x4c8v1b6n3r5t0w2y8p";
    const INVITE_KEY: &str = "ccb342c6649ef79ce977c76bc83b944e778253cb1899167be279246c0f3774c1";

    #[test]
    fn a_secret_derives_the_invite_key_a_room_is_registered_with() {
        assert_eq!(invite_key(ROOM, SECRET).as_deref(), Some(INVITE_KEY));
        assert_ne!(
            invite_key(&"0".repeat(26), SECRET).as_deref(),
            Some(INVITE_KEY),
            "bound to its room"
        );
        assert_eq!(invite_key(ROOM, "short"), None);
        assert_eq!(
            invite_key(ROOM, "k7qz2m9x4c8v1b6n3r5t0w2y8u"),
            None,
            "u is not in it"
        );
        assert_eq!(
            invite_key(ROOM, &SECRET.to_uppercase()),
            None,
            "lower case only"
        );
    }

    #[test]
    fn random_bytes_make_a_secret_of_the_alphabet() {
        let secret = secret_from(&[0xff; SECRET_LEN]);
        assert!(is_secret(&secret), "{secret}");
        assert_eq!(secret, "z".repeat(52));
        assert_eq!(secret_from(&[0; SECRET_LEN]), "0".repeat(52));
        let mut last = [0u8; SECRET_LEN];
        last[SECRET_LEN - 1] = 1;
        assert_ne!(secret_from(&last), secret_from(&[0; SECRET_LEN]), "the last byte counts");
    }
}

#[cfg(test)]
#[path = "invite_secret_test.rs"]
mod invite_secret_test;
