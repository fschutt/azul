//! The engine on its own: what it promises in `engine.rs`. What it does with the files of GnuPG is in
//! `gnupg_test.rs`.

use azul_crypto::{
    rng::{testing::SeqRng, OsRng},
    RngError,
};

use super::*;
use crate::engine::{NoCerts, Validity};

const T0: i64 = 1_790_000_000;
const DAY: i64 = 24 * 3600;

fn limits() -> Limits {
    Limits::default()
}

pub(crate) fn new_key(user_id: &str, expires: Option<i64>) -> SecretKey {
    Rpgp.create(&NewKey { user_id: user_id.into(), created: T0, expires }, &mut OsRng).unwrap()
}

fn ada() -> SecretKey {
    new_key("Ada Lovelace <ada@example.org>", None)
}

struct Known(Vec<Cert>);

impl Certs for Known {
    fn with_id(&self, id: KeyId) -> Vec<Cert> {
        self.0.iter().filter(|c| c.has_id(id)).cloned().collect()
    }
}

fn status(found: &[Found]) -> &Status {
    assert_eq!(found.len(), 1);
    &found[0].status
}

#[test]
fn a_new_key_says_what_it_is_for() {
    let key = new_key("Ada Lovelace <ada@example.org>", Some(T0 + 30 * DAY));
    let cert = &key.cert;
    assert_eq!(cert.algorithm, crate::engine::Algorithm::Curve25519);
    assert_eq!((cert.created, cert.expires, cert.revoked), (T0, Some(T0 + 30 * DAY), false));
    assert_eq!(cert.user_ids, ["Ada Lovelace <ada@example.org>"]);
    assert_eq!((cert.signing_ids.clone(), cert.encryption_ids.len()), (vec![cert.fingerprint.key_id()], 1));
    assert_ne!(cert.signing_ids, cert.encryption_ids);
    assert_eq!((cert.for_encryption(T0), cert.for_encryption(T0 + 30 * DAY)), (Validity::Valid, Validity::Expired(T0 + 30 * DAY)));
    // What is given out is read again as the same, and holds no secret.
    assert_eq!(Rpgp.public_keys(&cert.data, &limits()).unwrap(), std::slice::from_ref(cert));
    let secret = key.secret.expose();
    assert_eq!(Rpgp.public_keys(secret, &limits()), Err(Error::Refused("secret-key")));
    assert_eq!(Rpgp.secret_keys(secret, None, &limits()).unwrap()[0].cert, *cert);
    assert!(secret.len() > cert.data.len() + 64);
}

#[test]
fn a_user_id_without_an_address_or_with_a_line_break_is_refused() {
    for bad in ["Ada", "", "Ada\r\n <ada@example.org>", "a@b.org, c@d.org"] {
        let new = NewKey { user_id: bad.into(), created: T0, expires: None };
        assert!(matches!(Rpgp.create(&new, &mut OsRng), Err(Error::Refused("user-id"))), "{bad:?}");
    }
    let past = NewKey { user_id: "a@b.org".into(), created: T0, expires: Some(T0) };
    assert!(matches!(Rpgp.create(&past, &mut OsRng), Err(Error::Refused("expiry"))));
}

#[test]
fn a_message_reaches_its_recipients_and_nobody_else() {
    let (ada, ben, eve) = (ada(), new_key("ben@example.org", None), new_key("eve@example.org", None));
    let plain = "the plan \u{fc}\r\n".repeat(1000).into_bytes();
    let sealed = Rpgp.seal(&plain, &[&ben.cert, &ada.cert], Some(&ada), T0 + 5, &mut OsRng).unwrap();
    let named = Rpgp.recipients(&sealed, &limits()).unwrap();
    assert_eq!((named.ids, named.hidden), (vec![ben.cert.encryption_ids[0], ada.cert.encryption_ids[0]], 0));
    for key in [&ben, &ada] {
        let opened = Rpgp.open(&sealed, key, &Known(vec![ada.cert.clone()]), T0 + 9, &limits(), &mut OsRng).unwrap();
        assert_eq!(opened.plain.expose(), plain);
        assert_eq!(status(&opened.signatures), &Status::Good(ada.cert.clone()));
        assert_eq!(opened.signatures[0].made, T0 + 5);
    }
    assert!(matches!(Rpgp.open(&sealed, &eve, &NoCerts, T0 + 9, &limits(), &mut OsRng), Err(Error::KeyMissing)));
    let opened = Rpgp.open(&sealed, &ben, &NoCerts, T0 + 9, &limits(), &mut OsRng).unwrap();
    assert_eq!(status(&opened.signatures), &Status::UnknownKey);
}

#[test]
fn no_altered_message_gives_out_a_text() {
    let ada = ada();
    let sealed = Rpgp.seal(&b"0123456789abcdef".repeat(8), &[&ada.cert], Some(&ada), T0, &mut OsRng).unwrap();
    let mut opened = Vec::new();
    for at in 0..sealed.len() {
        let mut altered = sealed.clone();
        altered[at] ^= 0x04;
        if let Ok(got) = Rpgp.open(&altered, &ada, &NoCerts, T0, &limits(), &mut OsRng) {
            assert_eq!(got.plain.expose(), b"0123456789abcdef".repeat(8), "byte {at}");
            opened.push(at);
        }
        assert!(Rpgp.open(&sealed[..at], &ada, &NoCerts, T0, &limits(), &mut OsRng).is_err(), "cut at {at}");
    }
    // In the session key's packet the count of bits of a number, and the 0x40 in front of a point, are not needed.
    assert_eq!(sealed[12..15], [0x01, 0x07, 0x40]);
    assert!(opened.iter().all(|at| (13..15).contains(at)), "{opened:?}");
    assert!(Rpgp.open(&sealed, &ada, &NoCerts, T0, &limits(), &mut OsRng).is_ok());
}

#[test]
fn a_detached_signature_covers_every_byte() {
    let ada = ada();
    let data = b"Content-Type: text/plain\r\n\r\nhello \r\n";
    let made = Rpgp.sign(data, &ada, T0 + 1, &mut OsRng).unwrap();
    assert!(made.micalg == "pgp-sha512" || made.micalg == "pgp-sha256", "{}", made.micalg);
    let known = Known(vec![ada.cert.clone()]);
    let check = |data: &[u8], sig: &[u8]| Rpgp.verify(data, sig, &known, T0 + 2, &limits());
    assert_eq!(status(&check(data, &made.signature).unwrap()), &Status::Good(ada.cert.clone()));
    for at in 0..data.len() {
        let mut altered = data.to_vec();
        altered[at] ^= 1;
        assert_eq!(status(&check(&altered, &made.signature).unwrap()), &Status::Bad, "byte {at}");
    }
    // What the signature says of itself is covered (the hashed part), and its two numbers. The part that is not
    // signed only finds the key, and the count of bits before a number is not needed to read it.
    let sig = &made.signature;
    let number = |at: usize| usize::from(sig[at]) << 8 | usize::from(sig[at + 1]);
    let unhashed = 8 + number(6);
    let r = unhashed + 2 + number(unhashed) + 2;
    let s = r + 2 + number(r).div_ceil(8);
    assert_eq!(s + 2 + number(s).div_ceil(8), sig.len());
    for at in (2..unhashed).chain(r + 2..s).chain(s + 2..sig.len()) {
        let mut altered = sig.clone();
        altered[at] ^= 1;
        let good = check(data, &altered).is_ok_and(|found| found.iter().any(|f| matches!(f.status, Status::Good(_))));
        assert!(!good, "byte {at}");
    }
    assert_eq!(status(&Rpgp.verify(data, &made.signature, &NoCerts, T0 + 2, &limits()).unwrap()), &Status::UnknownKey);
}

#[test]
fn a_signature_counts_only_while_the_key_was_valid() {
    let ada = new_key("ada@example.org", Some(T0 + DAY));
    let made = Rpgp.sign(b"x", &ada, T0 + 10, &mut OsRng).unwrap().signature;
    let look = |cert: &Cert, now| Rpgp.verify(b"x", &made, &Known(vec![cert.clone()]), now, &limits()).unwrap();
    assert!(matches!(status(&look(&ada.cert, T0 + 9 * DAY)), Status::Good(_)), "made in time, read later");
    assert!(matches!(Rpgp.sign(b"x", &ada, T0 + DAY, &mut OsRng), Err(Error::Refused("signing-key"))));
    // The key says later that it had ended before.
    let shorter = Rpgp.set_expiry(&ada, Some(T0 + 5), T0 + 20, &mut OsRng).unwrap();
    assert!(matches!(status(&look(&shorter.cert, T0 + 30)), Status::Expired(_)));
    let revoked = Rpgp.revoke(&ada, RevocationReason::Compromised, T0 + 20, &mut OsRng).unwrap();
    assert!(matches!(status(&look(&revoked.cert, T0 + 30)), Status::Revoked(_)));
    assert!(matches!(Rpgp.sign(b"x", &revoked, T0 + 30, &mut OsRng), Err(Error::Refused("signing-key"))));
    // A date in the future says nothing.
    assert_eq!(status(&look(&ada.cert, T0 - 2 * DAY)), &Status::Unsupported);
}

#[test]
fn a_message_signed_for_another_is_not_signed_for_me() {
    // Ben gets a signed message of Ada and sends her signature on to Cleo, encrypted again.
    let (ada, ben, cleo) = (ada(), new_key("ben@example.org", None), new_key("cleo@example.org", None));
    let sealed = Rpgp.seal(b"I agree", &[&ben.cert], Some(&ada), T0, &mut OsRng).unwrap();
    let data = packets::sealed(&sealed, &limits()).unwrap().data;
    let Message::Encrypted { esk, .. } = Message::from_bytes(Cursor::new(data.clone())).unwrap() else { panic!() };
    let session = session_key(&esk, &read_secret(&ben).unwrap().0).unwrap();
    let PlainSessionKey::V3_4 { sym_alg, key } = &session else { panic!() };
    let cleos = read_cert(&cleo.cert).unwrap();
    let again =
        PublicKeyEncryptedSessionKey::from_session_key_v3(&mut Source::new(&mut OsRng), key, *sym_alg, &cleos.key.public_subkeys[0].key, false)
            .unwrap();
    let mut wrapped = Vec::new();
    packet::PacketTrait::to_writer_with_header(&again, &mut wrapped).unwrap();
    // The encrypted text as it was, behind the new session key packet.
    let start = packets::frame(&data, &limits()).unwrap()[1].range.start;
    wrapped.extend_from_slice(&data[start..]);
    let known = Known(vec![ada.cert.clone()]);
    let at_cleo = Rpgp.open(&wrapped, &cleo, &known, T0, &limits(), &mut OsRng).unwrap();
    assert_eq!(at_cleo.plain.expose(), b"I agree");
    assert_eq!(status(&at_cleo.signatures), &Status::Bad);
    let at_ben = Rpgp.open(&sealed, &ben, &known, T0, &limits(), &mut OsRng).unwrap();
    assert!(matches!(status(&at_ben.signatures), Status::Good(_)));
}

#[test]
fn a_new_expiry_reaches_an_old_copy_and_a_revocation_stays() {
    let ada = new_key("ada@example.org", Some(T0 + DAY));
    let longer = Rpgp.set_expiry(&ada, Some(T0 + 9 * DAY), T0, &mut OsRng).unwrap();
    assert_eq!(longer.cert.expires, Some(T0 + 9 * DAY));
    let never = Rpgp.set_expiry(&longer, None, T0 + 60, &mut OsRng).unwrap();
    assert_eq!(never.cert.expires, None);
    for (a, b) in [(&ada, &longer), (&longer, &ada)] {
        assert_eq!(Rpgp.merge(&a.cert, &b.cert, &limits()).unwrap().expires, Some(T0 + 9 * DAY));
    }
    let revoked = Rpgp.revoke(&ada, RevocationReason::Retired, T0 + 5, &mut OsRng).unwrap();
    assert!(revoked.cert.revoked && revoked.cert.user_ids == ada.cert.user_ids);
    for (a, b) in [(&revoked, &never), (&never, &revoked)] {
        assert!(Rpgp.merge(&a.cert, &b.cert, &limits()).unwrap().revoked);
    }
    assert!(matches!(Rpgp.seal(b"x", &[&revoked.cert], None, T0, &mut OsRng), Err(Error::Refused("recipient-key"))));
    assert!(matches!(Rpgp.seal(b"x", &[&ada.cert], None, T0 + 2 * DAY, &mut OsRng), Err(Error::Refused("recipient-key"))));
    assert_eq!(Rpgp.merge(&ada.cert, &new_key("ada@example.org", None).cert, &limits()), Err(Error::Refused("another-key")));
    // A revoked key still opens what was sent to it.
    let sealed = Rpgp.seal(b"x", &[&ada.cert], None, T0, &mut OsRng).unwrap();
    assert!(Rpgp.open(&sealed, &revoked, &NoCerts, T0, &limits(), &mut OsRng).is_ok());
}

/// The packets of a key: the key, its user ID with a signature, the subkey with a signature.
fn split(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut rest = data;
    while !rest.is_empty() {
        // Everything here is written in the new form with one or two length bytes.
        let len = match rest[1] {
            n @ 0..=191 => 2 + usize::from(n),
            n => 3 + ((usize::from(n) - 192) << 8) + usize::from(rest[2]) + 192,
        };
        starts.push(&rest[..len]);
        rest = &rest[len..];
    }
    starts
}

#[test]
fn what_a_key_did_not_sign_itself_does_not_count() {
    let (ada, eve) = (ada(), new_key("Ada <ada@example.org>", None));
    let (a, e) = (split(&ada.cert.data), split(&eve.cert.data));
    assert_eq!((a.len(), e.len()), (5, 5));
    let read = |parts: &[&[u8]]| Rpgp.public_keys(&parts.concat(), &limits());
    // Eve's subkey behind Ada's key: messages to Ada would go to Eve.
    let mixed = read(&[a[0], a[1], a[2], e[3], e[4]]).unwrap();
    assert!(mixed[0].encryption_ids.is_empty());
    let mixed = read(&[a[0], a[1], a[2], a[3], a[4], e[3], a[4]]).unwrap();
    assert_eq!(mixed[0], ada.cert);
    // A name that the key did not certify.
    let named = read(&[a[0], a[1], a[2], e[1], e[2], a[3], a[4]]).unwrap();
    assert_eq!(named[0].user_ids, ada.cert.user_ids);
    assert_eq!(read(&[a[0], e[1], e[2], a[3], a[4]]), Err(Error::Refused("no-self-signature")));
    // Everything twice is the same key once.
    assert_eq!(read(&[a[0], a[1], a[2], a[1], a[2], a[3], a[4], a[3], a[4]]).unwrap()[0], ada.cert);
    // Without the certification there is nothing.
    assert!(read(&[a[0], a[1], a[3], a[4]]).is_err());
}

#[test]
fn a_locked_key_opens_with_its_passphrase_only() {
    let ada = ada();
    let pass = SecretText::new("correct horse".into());
    let locked = Rpgp.lock(&ada, &pass, &mut OsRng).unwrap();
    let open = |p: Option<&str>| Rpgp.secret_keys(&locked, p.map(|p| SecretText::new(p.into())).as_ref(), &limits());
    let keys = open(Some("correct horse")).unwrap();
    assert_eq!((keys.len(), keys[0].secret.expose()), (1, ada.secret.expose()));
    for wrong in [None, Some(""), Some("correct horsf")] {
        assert!(matches!(open(wrong), Err(Error::WrongPassphrase)), "{wrong:?}");
    }
    // The secret numbers are the end of the two packets that the public key does not have. No part of them is in
    // the locked form.
    let secret = ada.secret.expose();
    let holds = |data: &[u8], part: &[u8]| data.windows(part.len()).any(|w| w == part);
    let packets: Vec<&[u8]> =
        packets::frame(secret, &limits()).unwrap().into_iter().map(|p| &secret[p.range]).filter(|p| !holds(&ada.cert.data, p)).collect();
    assert_eq!(packets.len(), 2);
    for packet in packets {
        let numbers = &packet[packet.len() - 34..];
        assert!(holds(secret, numbers) && numbers.windows(8).all(|part| !holds(&locked, part)));
    }
}

#[test]
fn a_secret_half_that_does_not_fit_its_public_one_is_refused() {
    let (ada, eve) = (ada(), new_key("Ada Lovelace <ada@example.org>", None));
    let (mut key, _) = read_secret(&ada).unwrap();
    let (other, _) = read_secret(&eve).unwrap();
    // Ada's name and public key, Eve's secret numbers.
    let forged = packet::SecretKey::new(key.primary_key.public_key().clone(), other.primary_key.secret_params().clone());
    let Ok(forged) = forged else { return };
    key.primary_key = forged;
    assert!(Rpgp.secret_keys(&key.to_bytes().unwrap(), None, &limits()).is_err());
}

#[test]
fn a_passphrase_that_asks_for_too_much_work_is_refused() {
    let ada = ada();
    let locked = |s2k: StringToKey| {
        let (mut key, _) = read_secret(&ada).unwrap();
        let sym_alg = SymmetricKeyAlgorithm::AES256;
        let params = match s2k {
            StringToKey::Argon2 { .. } => S2kParams::Aead { sym_alg, aead_mode: AeadAlgorithm::Ocb, s2k, nonce: vec![0; 15].into() },
            _ => S2kParams::Cfb { sym_alg, s2k, iv: vec![0; 16].into() },
        };
        key.primary_key.set_password_with_s2k(&"x".into(), params).unwrap();
        key.to_bytes().unwrap()
    };
    let small = Limits { s2k_memory_kib: 1 << 10, s2k_bytes: 1 << 20, ..limits() };
    let read = |data: Vec<u8>| Rpgp.secret_keys(&data, Some(&SecretText::new("x".into())), &small).map(|_| ());
    assert!(matches!(
        read(locked(StringToKey::Argon2 { salt: [0; 16], t: 1, p: 1, m_enc: 11 })),
        Err(Error::TooLarge { what: "passphrase-memory", .. })
    ));
    assert!(matches!(
        read(locked(StringToKey::Argon2 { salt: [0; 16], t: 17, p: 1, m_enc: 4 })),
        Err(Error::TooLarge { what: "passphrase-passes", .. })
    ));
    assert!(matches!(
        read(locked(StringToKey::IteratedAndSalted { hash_alg: HashAlgorithm::Sha256, salt: [0; 8], count: 224 })),
        Err(Error::TooLarge { what: "passphrase-work", .. })
    ));
    assert_eq!(read(locked(StringToKey::IteratedAndSalted { hash_alg: HashAlgorithm::Sha256, salt: [0; 8], count: 96 })), Ok(()));
}

fn bomb(plain: &[u8], to: &Cert, layers: usize) -> Vec<u8> {
    let mut rng = OsRng;
    let source = &mut Source::new(&mut rng);
    let recipient = read_cert(to).unwrap();
    let mut builder = MessageBuilder::from_bytes("", plain.to_vec()).seipd_v1(source, SymmetricKeyAlgorithm::AES256);
    if layers > 0 {
        builder.compression(CompressionAlgorithm::ZLIB);
    }
    builder.encrypt_to_key(source, &recipient.key.public_subkeys[0].key).unwrap();
    builder.to_vec(source).unwrap()
}

#[test]
fn an_old_cipher_is_refused() {
    let ada = ada();
    for (cipher, opens) in [(SymmetricKeyAlgorithm::TripleDES, false), (SymmetricKeyAlgorithm::CAST5, false), (SymmetricKeyAlgorithm::AES128, true)] {
        let mut rng = OsRng;
        let source = &mut Source::new(&mut rng);
        let mut builder = MessageBuilder::from_bytes("", b"x".to_vec()).seipd_v1(source, cipher);
        builder.encrypt_to_key(source, &read_cert(&ada.cert).unwrap().key.public_subkeys[0].key).unwrap();
        let sealed = builder.to_vec(source).unwrap();
        let got = Rpgp.open(&sealed, &ada, &NoCerts, T0, &limits(), &mut OsRng).map(|o| o.plain.expose().to_vec());
        assert_eq!(got, if opens { Ok(b"x".to_vec()) } else { Err(Error::Refused("weak-cipher")) }, "{cipher:?}");
    }
}

/// A signing subkey agrees to its place with a signature of its own. Without that one, Eve could bind the subkey of
/// somebody else and say that she signed what that person signed.
#[test]
fn a_signing_subkey_counts_only_with_its_own_signature() {
    let mut rng = OsRng;
    let source = &mut Source::new(&mut rng);
    let (key, _) = read_secret(&ada()).unwrap();
    let primary = &key.primary_key;
    let created = time(T0).unwrap();
    let (public, secret) = KeyType::Ed25519Legacy.generate(source).unwrap();
    let public = PubKeyInner::new(KeyVersion::V4, KeyType::Ed25519Legacy.to_alg(), created, None, public).unwrap();
    let sub = packet::SecretSubkey::new(packet::PublicSubkey::from_inner(public).unwrap(), secret).unwrap();
    let back = |typ, by_sub: bool, source: &mut Source<'_>| {
        let config = config(&sub, typ, T0, Vec::new(), source).unwrap();
        if by_sub {
            config.sign_primary_key_binding(&sub, sub.public_key(), &Password::empty(), primary.public_key()).unwrap()
        } else {
            config.sign_primary_key_binding(primary, sub.public_key(), &Password::empty(), primary.public_key()).unwrap()
        }
    };
    let good = back(SignatureType::KeyBinding, true, source);
    let by_primary = back(SignatureType::KeyBinding, false, source);
    let mut flags = KeyFlags::default();
    flags.set_sign(true);
    for (embedded, counts) in [(Some(good), true), (Some(by_primary), false), (None, false)] {
        let mut says = vec![SubpacketData::KeyFlags(flags.clone())];
        says.extend(embedded.map(|sig| SubpacketData::EmbeddedSignature(Box::new(sig))));
        let bound = config(primary, SignatureType::SubkeyBinding, T0, says, source)
            .unwrap()
            .sign_subkey_binding(primary, primary.public_key(), &Password::empty(), sub.public_key())
            .unwrap();
        let mut public = key.to_public_key();
        public.public_subkeys.push(SignedPublicSubKey { key: sub.public_key().clone(), signatures: vec![bound] });
        let cert = Rpgp.public_keys(&public.to_bytes().unwrap(), &limits()).unwrap().remove(0);
        let id = fingerprint_of(sub.public_key()).unwrap().key_id();
        assert_eq!(cert.signing_ids.contains(&id), counts);
        assert!(!cert.encryption_ids.contains(&id));
    }
}

#[test]
fn compressed_data_is_unpacked_and_a_bomb_is_not() {
    let ada = ada();
    let text = b"compress me ".repeat(500);
    let open = |data: &[u8], limits: &Limits| Rpgp.open(data, &ada, &NoCerts, T0, limits, &mut OsRng).map(|o| o.plain.expose().to_vec());
    assert_eq!(open(&bomb(&text, &ada.cert, 1), &limits()).unwrap(), text);
    let zeros = bomb(&vec![0; 20_000_000], &ada.cert, 1);
    assert!(zeros.len() < 100_000);
    assert!(matches!(open(&zeros, &limits()), Err(Error::TooLarge { what: "plain", .. })));
    let small = Limits { plain: 1000, ..limits() };
    assert!(matches!(open(&bomb(&[7; 1001], &ada.cert, 0), &small), Err(Error::TooLarge { .. })));
    assert_eq!(open(&bomb(&[7; 1000], &ada.cert, 0), &small).unwrap().len(), 1000);
    let flat = Limits { nesting: 0, ..limits() };
    assert!(matches!(open(&bomb(&text, &ada.cert, 1), &flat), Err(Error::TooLarge { what: "nesting", .. })));
}

#[test]
fn a_random_source_that_fails_gives_nothing_out() {
    struct Dry;
    impl Rng for Dry {
        fn fill(&mut self, _: &mut [u8]) -> Result<(), RngError> {
            Err(RngError)
        }
    }
    let ada = ada();
    let new = NewKey { user_id: "a@b.org".into(), created: T0, expires: None };
    assert!(matches!(Rpgp.create(&new, &mut Dry), Err(Error::Rng)));
    assert!(matches!(Rpgp.seal(b"x", &[&ada.cert], None, T0, &mut Dry), Err(Error::Rng)));
    assert!(matches!(Rpgp.lock(&ada, &SecretText::new("x".into()), &mut Dry), Err(Error::Rng)));
    // One that ends in the middle.
    for bytes in [16, 40, 70] {
        assert!(matches!(Rpgp.seal(b"x", &[&ada.cert], None, T0, &mut SeqRng::counting(1, bytes)), Err(Error::Rng)), "{bytes}");
    }
}

#[test]
fn rsa_is_blinded_in_the_whole_build() {
    const { assert!(azul_crypto::compat::RSA_ALWAYS_BLINDED) }
}

#[test]
fn only_one_address_of_a_key_is_passed_on() {
    let ada = ada();
    let one = Rpgp.only_address(&ada.cert, "Ada@example.org", &limits()).unwrap();
    assert_eq!(one, ada.cert);
    assert_eq!(Rpgp.only_address(&ada.cert, "ben@example.org", &limits()), Err(Error::Refused("user-id")));
}

#[test]
fn hostile_bytes_never_panic() {
    // The first look of a fuzzer; the long runs are in fuzz/.
    let ada = ada();
    let sealed = Rpgp.seal(b"text", &[&ada.cert], Some(&ada), T0, &mut OsRng).unwrap();
    let signature = Rpgp.sign(b"text", &ada, T0, &mut OsRng).unwrap().signature;
    let known = Known(vec![ada.cert.clone()]);
    let mut noise = Blake3Stream::keyed(&[1; 32], b"noise");
    for seed in [&ada.cert.data[..], ada.secret.expose(), &sealed, &signature] {
        for _ in 0..400 {
            let mut data = seed.to_vec();
            let mut dice = [0u8; 8];
            noise.fill(&mut dice);
            for pair in dice.chunks(2) {
                let at = usize::from(pair[0]) * data.len() / 256;
                data[at] = pair[1];
            }
            let _ = Rpgp.public_keys(&data, &limits());
            let _ = Rpgp.secret_keys(&data, None, &limits());
            let _ = Rpgp.recipients(&data, &limits());
            let _ = Rpgp.open(&data, &ada, &known, T0, &limits(), &mut OsRng);
            let _ = Rpgp.verify(b"text", &data, &known, T0, &limits());
        }
    }
}

/// A part of a signature that is marked as critical and not understood makes it void (RFC 9580, section 5.2.3.7).
#[test]
fn an_unknown_critical_part_makes_a_signature_void() {
    let ada = ada();
    let (key, _) = read_secret(&ada).unwrap();
    let notation = || SubpacketData::Notation(packet::Notation { readable: true, name: "x@example.org".into(), value: "y".into() });
    for (part, wanted) in [(Subpacket::regular(notation()), Status::Good(ada.cert.clone())), (Subpacket::critical(notation()), Status::Unsupported)] {
        let mut config = SignatureConfig::v4(SignatureType::Binary, key.primary_key.algorithm(), HashAlgorithm::Sha512);
        (config.hashed_subpackets, config.unhashed_subpackets) = parts(&key.primary_key, T0, Vec::new()).unwrap();
        config.hashed_subpackets.push(part.unwrap());
        let made = config.sign(&Boxed(&key.primary_key), &Password::empty(), &b"x"[..]).unwrap();
        let made = DetachedSignature::new(made).to_bytes().unwrap();
        let found = Rpgp.verify(b"x", &made, &Known(vec![ada.cert.clone()]), T0, &limits()).unwrap();
        assert_eq!(status(&found), &wanted);
    }
}

// ==== what the security review of 22 December 2026 found ====

/// The key with one more subkey for encryption, as GnuPG and Thunderbird make them.
fn with_new_subkey(old: &SecretKey, created: i64) -> SecretKey {
    let mut rng = OsRng;
    let source = &mut Source::new(&mut rng);
    let (mut full, _) = read_secret(old).unwrap();
    let kind = KeyType::ECDH(ECCCurve::Curve25519Legacy);
    let (public, secret) = kind.generate(source).unwrap();
    let public = PubKeyInner::new(KeyVersion::V4, kind.to_alg(), time(created).unwrap(), None, public).unwrap();
    let sub = packet::SecretSubkey::new(packet::PublicSubkey::from_inner(public).unwrap(), secret).unwrap();
    let mut flags = KeyFlags::default();
    flags.set_encrypt_comms(true);
    let bound = config(&full.primary_key, SignatureType::SubkeyBinding, created, vec![SubpacketData::KeyFlags(flags)], source)
        .unwrap()
        .sign_subkey_binding(&full.primary_key, full.primary_key.public_key(), &Password::empty(), sub.public_key())
        .unwrap();
    full.secret_subkeys.push(SignedSecretSubKey::new(sub, vec![bound]));
    finish(full).unwrap()
}

#[derive(Default)]
struct Folder(std::cell::RefCell<std::collections::BTreeMap<String, Vec<u8>>>);

impl crate::custody::KeyFiles for Folder {
    fn read(&self, name: &str) -> std::io::Result<Option<Vec<u8>>> {
        Ok(self.0.borrow().get(name).cloned())
    }
    fn write(&self, name: &str, bytes: &[u8]) -> std::io::Result<()> {
        self.0.borrow_mut().insert(name.into(), bytes.to_vec());
        Ok(())
    }
    fn remove(&self, name: &str) -> std::io::Result<()> {
        self.0.borrow_mut().remove(name);
        Ok(())
    }
}

fn custody<'a>(files: &'a Folder, ring: &'a dyn azul_storage::keyring::KeyringStore, limits: &'a Limits) -> crate::custody::Custody<'a> {
    crate::custody::Custody { files, ring, engine: &Rpgp, scope: "azmail/1".into(), limits }
}

const ADA: &str = "ada@example.org";

#[test]
fn another_copy_of_an_own_key_takes_no_subkey_away() {
    let (files, ring, limits) = (Folder::default(), azul_storage::keyring::MemoryKeyring::new(), limits());
    let own = custody(&files, &ring, &limits);
    let old = ada();
    let (one, two) = (with_new_subkey(&old, T0 + 1000), with_new_subkey(&old, T0 + 2000));
    let sealed_to = |key: &SecretKey| Rpgp.seal(b"x", &[&key.cert], None, T0 + 3000, &mut OsRng).unwrap();
    let (to_old, to_one, to_two) = (sealed_to(&old), sealed_to(&one), sealed_to(&two));
    let opens = |message: &[u8]| Rpgp.open(message, &own.open(&old.cert.fingerprint).unwrap(), &NoCerts, T0 + 3000, &limits, &mut OsRng).is_ok();
    own.keep(&one, ADA, &mut OsRng).unwrap();
    assert!(opens(&to_one) && !opens(&to_two));
    // An older copy adds nothing and takes nothing; one with another subkey adds it.
    own.keep(&old, ADA, &mut OsRng).unwrap();
    assert!(opens(&to_one) && opens(&to_old));
    own.keep(&two, ADA, &mut OsRng).unwrap();
    assert!(opens(&to_old) && opens(&to_one) && opens(&to_two));
    let list = own.list().unwrap();
    assert_eq!((list.len(), list[0].cert.encryption_ids.len()), (1, 3));
    assert_eq!(own.open(&old.cert.fingerprint).unwrap().cert, list[0].cert, "the file and the list say the same");
}

#[test]
fn another_copy_of_an_own_key_keeps_what_was_said_of_it_later() {
    let (files, ring, limits) = (Folder::default(), azul_storage::keyring::MemoryKeyring::new(), limits());
    let own = custody(&files, &ring, &limits);
    let old = ada();
    let short = Rpgp.set_expiry(&old, Some(T0 + DAY), T0 + 10, &mut OsRng).unwrap();
    own.keep(&short, ADA, &mut OsRng).unwrap();
    own.keep(&old, ADA, &mut OsRng).unwrap();
    assert_eq!(own.open(&old.cert.fingerprint).unwrap().cert.expires, Some(T0 + DAY));
    let gone = Rpgp.revoke(&short, RevocationReason::Compromised, T0 + 20, &mut OsRng).unwrap();
    own.keep(&gone, ADA, &mut OsRng).unwrap();
    own.keep(&old, ADA, &mut OsRng).unwrap();
    // The secret file itself is revoked, so a recovery file made of it is too.
    let kept = own.open(&old.cert.fingerprint).unwrap();
    assert!(kept.cert.revoked && own.list().unwrap()[0].cert.revoked);
    let made = crate::recovery::make(&kept, &Rpgp, &mut OsRng).unwrap();
    let back = crate::recovery::open(made.file.as_bytes(), made.code.expose(), &Rpgp, &limits).unwrap();
    assert!(back[0].cert.revoked);
}

#[test]
fn a_copy_that_lacks_a_part_does_not_replace_a_key_that_does_not_open() {
    let (files, ring, limits) = (Folder::default(), azul_storage::keyring::MemoryKeyring::new(), limits());
    let own = custody(&files, &ring, &limits);
    let old = ada();
    let new = with_new_subkey(&old, T0 + 1000);
    own.keep(&new, ADA, &mut OsRng).unwrap();
    let whole = files.0.borrow().clone();
    let name = whole.keys().find(|name| name.ends_with(".key")).unwrap().clone();
    let mut damaged = whole.clone();
    *damaged.get_mut(&name).unwrap().last_mut().unwrap() ^= 1;
    let mut missing = whole.clone();
    missing.remove(&name);
    for state in [damaged, missing] {
        *files.0.borrow_mut() = state.clone();
        assert_eq!(own.keep(&old, ADA, &mut OsRng), Err(Error::Refused("own-key-incomplete")));
        assert_eq!(*files.0.borrow(), state, "nothing was written");
        own.keep(&new, ADA, &mut OsRng).unwrap();
        assert_eq!(own.open(&old.cert.fingerprint).unwrap().cert, new.cert);
    }
    // A keyring that does not answer now may answer later: the file stays.
    struct Silent;
    impl azul_storage::keyring::KeyringStore for Silent {
        fn get(&self, _: &str) -> Result<Option<String>, azul_storage::keyring::KeyringError> {
            Err(azul_storage::keyring::KeyringError::Denied)
        }
        fn set(&self, _: &str, _: &str) -> Result<(), azul_storage::keyring::KeyringError> {
            Err(azul_storage::keyring::KeyringError::Denied)
        }
        fn delete(&self, _: &str) -> Result<(), azul_storage::keyring::KeyringError> {
            Err(azul_storage::keyring::KeyringError::Denied)
        }
    }
    let before = files.0.borrow().clone();
    assert!(matches!(custody(&files, &Silent, &limits).keep(&new, ADA, &mut OsRng), Err(Error::Keyring(_))));
    assert_eq!(*files.0.borrow(), before);
}

/// A packet in the new form.
fn plain_packet(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![0xc0 | tag, 0xff];
    out.extend_from_slice(&u32::try_from(body.len()).unwrap().to_be_bytes());
    out.extend_from_slice(body);
    out
}

fn deflated(data: &[u8]) -> Vec<u8> {
    use std::io::Write as _;
    let mut zlib = flate2::write::ZlibEncoder::new(vec![2u8], flate2::Compression::best());
    zlib.write_all(data).unwrap();
    plain_packet(8, &zlib.finish().unwrap())
}

/// `inner` encrypted to `to`, whatever it is.
fn sealed_as_it_is(inner: &[u8], to: &Cert) -> Vec<u8> {
    use pgp::packet::PacketTrait as _;
    let mut rng = OsRng;
    let source = &mut Source::new(&mut rng);
    let cipher = SymmetricKeyAlgorithm::AES256;
    let session = cipher.new_session_key(source);
    let cert = read_cert(to).unwrap();
    let key = PublicKeyEncryptedSessionKey::from_session_key_v3(source, &session, cipher, &cert.key.public_subkeys[0].key, false).unwrap();
    let data = packet::SymEncryptedProtectedData::encrypt_seipdv1(source, cipher, session.as_ref(), inner).unwrap();
    let mut out = Vec::new();
    key.to_writer_with_header(&mut out).unwrap();
    data.to_writer_with_header(&mut out).unwrap();
    out
}

/// A signature packet of a version nobody knows, 64 MiB of zeros in a message of a few hundred bytes. The library kept
/// it whole in memory; now unpacking ends at the cap.
#[test]
fn a_signature_packet_is_no_bomb() {
    let ada = ada();
    let mut unknown = vec![0u8; 64 << 20];
    unknown[0] = 99;
    let mut inner = plain_packet(2, &unknown);
    drop(unknown);
    inner.extend(plain_packet(11, b"b\0\0\0\0\0hello"));
    let message = sealed_as_it_is(&deflated(&deflated(&inner)), &ada.cert);
    assert!(message.len() < 2000, "{}", message.len());
    let got = Rpgp.open(&message, &ada, &NoCerts, T0, &limits(), &mut OsRng);
    let cap = limits().ratio_free;
    assert!(matches!(&got, Err(Error::TooLarge { what: "plain", len, .. }) if *len <= cap + 1), "{got:?}");
}

/// Data with the newer integrity protection: no changed byte gives a text.
#[test]
fn no_altered_message_of_the_newer_form_gives_out_a_text() {
    let ada = ada();
    let text = b"0123456789abcdef".repeat(10);
    let mut rng = OsRng;
    let source = &mut Source::new(&mut rng);
    let cert = read_cert(&ada.cert).unwrap();
    for (aead, packed) in [(AeadAlgorithm::Ocb, false), (AeadAlgorithm::Ocb, true), (AeadAlgorithm::Eax, false), (AeadAlgorithm::Gcm, false)] {
        let mut builder = MessageBuilder::from_bytes("", text.clone()).seipd_v2(source, SymmetricKeyAlgorithm::AES256, aead, ChunkSize::C64B);
        if packed {
            builder.compression(CompressionAlgorithm::ZLIB);
        }
        builder.encrypt_to_key(source, &cert.key.public_subkeys[0].key).unwrap();
        let sealed = builder.to_vec(source).unwrap();
        let open = |data: &[u8]| Rpgp.open(data, &ada, &NoCerts, T0, &limits(), &mut OsRng).map(|o| o.plain.expose().to_vec());
        assert_eq!(open(&sealed).as_ref(), Ok(&text), "{aead:?}");
        let data = packets::frame(&sealed, &limits()).unwrap()[1].range.clone();
        for at in data.start + 6..data.end {
            let mut altered = sealed.clone();
            altered[at] ^= 1;
            assert!(open(&altered).is_err(), "{aead:?} byte {at}");
        }
    }
}

/// Counts how often a key is asked for.
struct Asked<'a>(&'a Cert, std::cell::Cell<usize>);

impl Certs for Asked<'_> {
    fn with_id(&self, id: KeyId) -> Vec<Cert> {
        self.1.set(self.1.get() + 1);
        self.0.has_id(id).then(|| self.0.clone()).into_iter().collect()
    }
}

#[test]
fn a_signature_that_names_a_thousand_keys_costs_no_more_than_a_few() {
    let ada = ada();
    let (key, _) = read_secret(&ada).unwrap();
    let mut config = SignatureConfig::v4(SignatureType::Binary, key.primary_key.algorithm(), HashAlgorithm::Sha512);
    (config.hashed_subpackets, config.unhashed_subpackets) = parts(&key.primary_key, T0, Vec::new()).unwrap();
    for n in 0..1000u16 {
        let id = if n % 2 == 0 { ada.cert.fingerprint.key_id().0 } else { [n as u8; 8] };
        config.unhashed_subpackets.push(Subpacket::regular(SubpacketData::IssuerKeyId(pgp::types::KeyId::from(id))).unwrap());
    }
    let made = DetachedSignature::new(config.sign(&Boxed(&key.primary_key), &Password::empty(), &b"x"[..]).unwrap()).to_bytes().unwrap();
    let asked = Asked(&ada.cert, std::cell::Cell::new(0));
    let found = Rpgp.verify(b"x", &made, &asked, T0, &limits()).unwrap();
    assert!(matches!(status(&found), Status::Good(_)));
    assert!(asked.1.get() <= ISSUERS, "{}", asked.1.get());
}
