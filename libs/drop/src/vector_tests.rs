//! The known-answer vector of suite 5 (`vectors/suite5.kat`): fixed inputs and the whole sealed file.
//! A second implementation checks itself against the same file; `azlin-crypto` does.

use crate::{
    entropy::{Entropy, EntropyError, Seeded},
    handover::to_hex,
    keys::DropSecret,
    plain::{self, DropMeta, Folder},
    seal, SUITE_HYBRID_1024,
};

const KAT: &str = include_str!("../vectors/suite5.kat");

fn field(name: &str) -> String {
    let prefix = format!("{name}=");
    KAT.lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .unwrap_or_else(|| panic!("the vector has no {name}"))
        .to_string()
}

fn bytes(name: &str) -> Vec<u8> {
    let text = field(name);
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

/// A random source that hands out given bytes, in order: what a second implementation feeds its own seal.
struct Fixed(Vec<u8>);

impl Entropy for Fixed {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        if self.0.len() < out.len() {
            return Err(EntropyError);
        }
        let rest = self.0.split_off(out.len());
        out.copy_from_slice(&self.0);
        self.0 = rest;
        Ok(())
    }
}

fn plaintext() -> Vec<u8> {
    let message = b"From: a@example.com\r\nSubject: kat\r\n\r\nhello\r\n";
    let meta = DropMeta::new(1_791_619_200, Folder::Inbox, &[String::from("$seen")]);
    plain::encode(&meta, message).unwrap()
}

#[test]
fn the_seeds_make_the_pinned_key_pair_and_the_pinned_file() {
    let (secret, public) =
        DropSecret::generate(&mut Seeded::new(field("seed_key").as_bytes())).unwrap();
    assert_eq!(to_hex(secret.expose()), field("secret"));
    assert_eq!(to_hex(public.bundle()), field("public"));
    assert_eq!(public.key_id_hex(), field("key_id"));
    assert_eq!(public.suite(), SUITE_HYBRID_1024);
    assert_eq!(to_hex(&plaintext()), field("plaintext"));
    let sealed = seal::seal(
        &public,
        field("ctx").as_bytes(),
        &plaintext(),
        &mut Seeded::new(field("seed_seal").as_bytes()),
    )
    .unwrap();
    assert_eq!(to_hex(&sealed), field("sealed"));
}

#[test]
fn the_three_pinned_draws_make_the_pinned_file_without_any_seed() {
    let (_, public) = DropSecret::generate(&mut Fixed(bytes("secret"))).unwrap();
    assert_eq!(to_hex(public.bundle()), field("public"));
    let mut draws = bytes("eph");
    draws.extend_from_slice(&bytes("kem"));
    draws.extend_from_slice(&bytes("nonce"));
    assert_eq!(draws.len(), 32 + 32 + 24);
    let sealed = seal::seal(
        &public,
        field("ctx").as_bytes(),
        &plaintext(),
        &mut Fixed(draws),
    )
    .unwrap();
    assert_eq!(to_hex(&sealed), field("sealed"));
}

#[test]
fn the_pinned_file_opens_with_the_pinned_secret_and_only_in_its_context() {
    let secret = DropSecret::from_bytes(SUITE_HYBRID_1024, &bytes("secret")).unwrap();
    let sealed = bytes("sealed");
    let opened = seal::open(
        &secret,
        &[SUITE_HYBRID_1024],
        field("ctx").as_bytes(),
        &sealed,
    )
    .unwrap();
    assert_eq!(opened.as_slice(), plaintext().as_slice());
    let moved = seal::open(
        &secret,
        &[SUITE_HYBRID_1024],
        b"drop:ffffffffffffffffffffffffffffffff",
        &sealed,
    );
    assert!(moved.is_err(), "another context does not open it");
    assert_eq!(sealed.len(), plaintext().len() + seal::OVERHEAD);
}
