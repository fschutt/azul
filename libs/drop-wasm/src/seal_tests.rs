//! The module seals the bytes of the known-answer vector of suite 5 and nothing else: the random
//! bytes come from the caller, so the same inputs give the same file.

use azlin_drop::{
    entropy::Seeded,
    handover::to_hex,
    keys::{DropPublic, DropSecret},
    DropPublicRecord, SUITE_HYBRID_1024,
};

use crate::{
    seal_into, Supplied, ENTROPY_LEN, ERR_ENTROPY, ERR_KEY, ERR_OUT, ERR_RECORD, ERR_TOO_LARGE,
    OVERHEAD,
};

const KAT: &str = include_str!("../../azlin-drop/vectors/suite5.kat");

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

pub(crate) fn record() -> Vec<u8> {
    let public = DropPublic::from_bundle(SUITE_HYBRID_1024, &bytes("public")).unwrap();
    serde_json::to_vec(&DropPublicRecord::of(&public)).unwrap()
}

pub(crate) fn draws() -> Vec<u8> {
    let mut draws = bytes("eph");
    draws.extend_from_slice(&bytes("kem"));
    draws.extend_from_slice(&bytes("nonce"));
    draws
}

#[test]
fn the_three_draws_of_the_vector_make_its_sealed_file() {
    assert_eq!(draws().len(), ENTROPY_LEN);
    let plaintext = bytes("plaintext");
    let mut out = vec![0u8; plaintext.len() + OVERHEAD];
    let written = seal_into(&record(), field("ctx").as_bytes(), &plaintext, &draws(), &mut out);
    assert_eq!(usize::try_from(written).unwrap(), out.len());
    assert_eq!(to_hex(&out), field("sealed"));
}

#[test]
fn more_random_bytes_than_a_seal_draws_change_nothing() {
    let plaintext = bytes("plaintext");
    let mut more = draws();
    more.extend_from_slice(&[0xee; 50]);
    let mut out = vec![0u8; plaintext.len() + OVERHEAD + 9];
    let written = seal_into(&record(), field("ctx").as_bytes(), &plaintext, &more, &mut out);
    assert_eq!(usize::try_from(written).unwrap(), plaintext.len() + OVERHEAD);
    assert_eq!(to_hex(&out[..usize::try_from(written).unwrap()]), field("sealed"));
}

#[test]
fn too_few_random_bytes_seal_nothing() {
    let plaintext = bytes("plaintext");
    let mut out = vec![0u8; plaintext.len() + OVERHEAD];
    let few = &draws()[..ENTROPY_LEN - 1];
    let code = seal_into(&record(), field("ctx").as_bytes(), &plaintext, few, &mut out);
    assert_eq!(code, ERR_ENTROPY);
    assert!(out.iter().all(|b| *b == 0), "nothing is written on an error");
}

#[test]
fn an_output_that_is_one_byte_short_is_refused() {
    let plaintext = bytes("plaintext");
    let mut out = vec![0u8; plaintext.len() + OVERHEAD - 1];
    let code = seal_into(&record(), field("ctx").as_bytes(), &plaintext, &draws(), &mut out);
    assert_eq!(code, ERR_OUT);
}

#[test]
fn a_plaintext_over_the_cap_of_a_drop_is_refused_before_anything_is_drawn() {
    let plaintext = vec![0u8; azlin_drop::seal::MAX_PLAINTEXT + 1];
    let code = seal_into(&record(), b"ctx", &plaintext, &[], &mut []);
    assert_eq!(code, ERR_TOO_LARGE);
}

#[test]
fn a_record_that_is_not_a_drop_key_is_refused_with_its_own_code() {
    let mut out = vec![0u8; 4096];
    let seal = |record: &[u8], out: &mut [u8]| seal_into(record, b"ctx", b"x", &draws(), out);
    assert_eq!(seal(b"not json", &mut out), ERR_RECORD);
    assert_eq!(seal(b"", &mut out), ERR_RECORD);
    assert_eq!(seal(b"{\"suite\":5}", &mut out), ERR_RECORD);
    let good = String::from_utf8(record()).unwrap();
    // A key id that is not the bundle's.
    let wrong_id = good.replace(&field("key_id"), "00000000000000000000000000000000");
    assert_ne!(wrong_id, good);
    assert_eq!(seal(wrong_id.as_bytes(), &mut out), ERR_RECORD);
    // A suite this module does not know.
    let unknown = good.replace("\"suite\":5", "\"suite\":4");
    assert_ne!(unknown, good);
    assert_eq!(seal(unknown.as_bytes(), &mut out), ERR_KEY);
    // A bundle of the wrong length for its suite.
    let short = DropPublicRecord {
        suite: SUITE_HYBRID_1024,
        key_id: field("key_id"),
        public: String::from("AAAA"),
    };
    assert_eq!(seal(&serde_json::to_vec(&short).unwrap(), &mut out), ERR_KEY);
}

#[test]
fn what_the_module_seals_opens_with_the_secret_in_its_context_only() {
    let (secret, public) = DropSecret::generate(&mut Seeded::new(b"azlin-drop-wasm key")).unwrap();
    let record = serde_json::to_vec(&DropPublicRecord::of(&public)).unwrap();
    let message = b"{\"v\":1,\"received\":1,\"folder\":\"Inbox\"}\nSubject: x\r\n\r\nbody\r\n";
    let mut random = vec![0u8; ENTROPY_LEN];
    azlin_drop::Entropy::fill(&mut Seeded::new(b"azlin-drop-wasm draws"), &mut random).unwrap();
    let mut out = vec![0u8; message.len() + OVERHEAD];
    let written = seal_into(&record, b"drop:0011", message, &random, &mut out);
    assert_eq!(usize::try_from(written).unwrap(), out.len());
    let opened = azlin_drop::open(&secret, &[SUITE_HYBRID_1024], b"drop:0011", &out).unwrap();
    assert_eq!(&opened[..], &message[..]);
    assert!(azlin_drop::open(&secret, &[SUITE_HYBRID_1024], b"drop:0012", &out).is_err());
}

#[test]
fn the_supplied_bytes_are_given_out_in_order_and_never_past_their_end() {
    let source = [1u8, 2, 3, 4, 5];
    let mut supplied = Supplied::new(&source);
    let (mut a, mut b, mut c) = ([0u8; 2], [0u8; 2], [0u8; 2]);
    azlin_drop::Entropy::fill(&mut supplied, &mut a).unwrap();
    azlin_drop::Entropy::fill(&mut supplied, &mut b).unwrap();
    assert_eq!((a, b), ([1, 2], [3, 4]));
    assert!(azlin_drop::Entropy::fill(&mut supplied, &mut c).is_err());
    assert_eq!(c, [0, 0], "a failed draw leaves the buffer alone");
    let mut last = [0u8; 1];
    azlin_drop::Entropy::fill(&mut supplied, &mut last).unwrap();
    assert_eq!(last, [5]);
}
