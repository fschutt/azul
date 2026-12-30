//! K1 (golden text), K13 (strict text), K14 (names) and the value types' strict spellings.

use std::collections::HashSet;

use azlin_proto::{b64, hex};
use azlin_regbase::{BoundError, SetError};

use super::{at, cert, half_of, map_id, revocation, signer, statement};
use crate::{
    key_from_text, key_id_from_text, key_id_text, key_text, signature_from_text, signature_text,
    Cert, IdError, KeySigner, MapKeyId, Name, NameError, Role, SignatureSet, SignerId,
    SignerPublic, SignerRevocation, Statement, TextError, CERT_DOMAIN, MAX_MAP_KEY_ID, MAX_NAME,
    MAX_TEXT, REVOKE_DOMAIN,
};

const MAP: u8 = 0x6d;
const PAYMENTS: u8 = 0x70;

/// The certificate of the K1 statement and the revocation of its key, both signed by map key `g2`.
struct Golden {
    cert: Cert,
    revocation: SignerRevocation,
}

impl Golden {
    fn new() -> Golden {
        let (map, pay) = (signer(MAP), signer(PAYMENTS));
        Golden {
            cert: cert(golden_statement(), "g2", &map),
            revocation: revocation(Role::Payments, &pay.key_id(), 1_800_000_000, "g2", &map),
        }
    }

    /// The text of the certificate, written by hand: only the base64 of the two binary values is computed.
    fn cert_text(&self) -> String {
        format!(
            "azlin-key-v1\nrole=payments\ngeneration=3\nkey={}\nnot_before=1798761600\n\
             not_after=1830297600\nname=payments-2027\nvoucher=g2\nsig={}\n",
            b64(&self.cert.statement.key.to_bytes()),
            b64(self.cert.sig.as_bytes()),
        )
    }

    /// The text of the revocation, written by hand like that of the certificate.
    fn revocation_text(&self) -> String {
        format!(
            "azlin-key-revoke-v1\nrole=payments\nkey={}\nfrom=1800000000\nvoucher=g2\nsig={}\n",
            hex(self.revocation.key.as_bytes()),
            b64(self.revocation.sig.as_bytes()),
        )
    }
}

fn golden_statement() -> Statement {
    statement(
        Role::Payments,
        3,
        &signer(PAYMENTS),
        1_798_761_600,
        Some(1_830_297_600),
        "payments-2027",
    )
}

/// `text` with `find` (which must stand in it exactly once) replaced.
fn replaced(text: &str, find: &str, replace: &str) -> String {
    assert_eq!(text.matches(find).count(), 1, "{find:?} stands once");
    text.replacen(find, replace, 1)
}

/// A public key with other bytes, as the text of a `key=` line.
fn odd_key(change: impl FnOnce(&mut Vec<u8>)) -> String {
    let mut bytes = signer(PAYMENTS).public_key().to_bytes();
    change(&mut bytes);
    b64(&bytes)
}

/// K1: one fixed statement encodes to the text written by hand, and decoding gives the statement back. The
/// classical half of the key is pinned to the public key an independent Ed25519 gives for the same seed.
#[test]
fn k1_statement_text_is_canonical_and_golden() {
    let pay = signer(PAYMENTS);
    let bundle = pay.public_key().to_bytes();
    assert_eq!(
        bundle.len(),
        2 + 32 + 2_592,
        "the suite, the two public keys"
    );
    assert_eq!(
        b64(&bundle[2..34]),
        "GSBMjDuoW6BZzRiskBe9AqGNpdEMaPt3mjS+Q+8Gd5E="
    );
    assert_eq!(pay.public_key().id(), pay.key_id());

    let golden = Golden::new();
    let written = golden.cert_text();
    let issued = &golden.cert;
    let text = issued.to_text().unwrap();
    assert_eq!(text, written, "the whole text, signatures included");
    let signed = issued.signed_text().unwrap();
    assert!(
        written.starts_with(&signed) && written[signed.len()..].starts_with("sig="),
        "the signed bytes are the text up to sig="
    );

    // parse(encode(x)) == x, and the one spelling
    let parsed = Cert::parse(&written).unwrap();
    assert_eq!(parsed, *issued);
    assert_eq!(parsed.to_text().unwrap(), written);

    // a window with no end is the word `none`, and round-trips too
    let open = Statement {
        not_after: None,
        ..golden_statement()
    };
    let open = cert(open, "g2", &signer(MAP));
    let open_text = open.to_text().unwrap();
    assert!(open_text.contains("\nnot_after=none\n"), "{open_text}");
    assert_eq!(Cert::parse(&open_text).unwrap(), open);

    // the revocation
    let written = golden.revocation_text();
    assert_eq!(golden.revocation.to_text().unwrap(), written);
    let parsed = SignerRevocation::parse(&written).unwrap();
    assert_eq!(parsed, golden.revocation);
    assert_eq!(parsed.to_text().unwrap(), written);
    assert_ne!(CERT_DOMAIN, REVOKE_DOMAIN);
    assert!(golden.cert_text().starts_with("azlin-key-v1\n"));
    assert!(written.starts_with("azlin-key-revoke-v1\n"));
}

/// The largest certificate there is fits the limit of a text: the longest name, the longest voucher, the longest
/// numbers.
#[test]
fn k1_the_largest_certificate_fits_the_limit() {
    let widest = Statement {
        role: Role::Operator,
        generation: u32::MAX,
        key: signer(PAYMENTS).public_key().clone(),
        not_before: at(i64::MAX - 1),
        not_after: Some(at(i64::MAX)),
        name: super::name(&"n".repeat(MAX_NAME)),
    };
    let largest = cert(widest, &"g".repeat(MAX_MAP_KEY_ID), &signer(MAP));
    let text = largest.to_text().unwrap();
    assert!(text.len() <= MAX_TEXT.to_usize(), "{} bytes", text.len());
    assert_eq!(Cert::parse(&text).unwrap(), largest);
}

/// A text that cannot exist: a statement whose window holds no second, or a negative time, has no text, and
/// nothing signs it.
#[test]
fn k1_a_statement_with_no_valid_text_has_none() {
    let map = signer(MAP);
    let pay = signer(PAYMENTS);
    let sig = map.sign(&CERT_DOMAIN, b"some text").unwrap();
    for (label, not_before, not_after, want) in [
        ("empty window", 1_000, Some(1_000), TextError::EmptyWindow),
        ("window backwards", 1_000, Some(999), TextError::EmptyWindow),
        (
            "negative start",
            -1,
            None,
            TextError::BadNumber("not_before"),
        ),
        (
            "negative end",
            5,
            Some(-1),
            TextError::BadNumber("not_after"),
        ),
    ] {
        let bad = statement(Role::Payments, 1, &pay, not_before, not_after, "x");
        assert_eq!(bad.validate(), Err(want.clone()), "{label}");
        let signed = Cert::issue(bad.clone(), map_id("g1"), &map);
        assert_eq!(
            signed,
            Err(want.clone().into()),
            "{label}: nothing is signed"
        );
        let unsigned = Cert {
            statement: bad,
            voucher: map_id("g1"),
            sig: sig.clone(),
        };
        assert_eq!(unsigned.to_text(), Err(want), "{label}: no text");
    }
    let negative = revocation_with_from(&pay, -1, &map);
    assert_eq!(negative, Err(TextError::BadNumber("from").into()));
}

/// The key of a metadata group was stolen. The operator's word that ends it names the kind of the key, so it ends no payments key that
/// somebody gave the same bytes.
#[test]
fn a_word_that_ends_the_key_of_a_group_reads_back_with_its_kind() {
    let (map, stolen) = (signer(MAP), signer(PAYMENTS));
    let ends = |role| {
        SignerRevocation::issue(role, stolen.key_id(), at(1_800_000_000), map_id("g2"), &map)
            .unwrap()
    };
    let group = ends(Role::Group);
    let text = group.to_text().unwrap();
    assert!(text.starts_with("azlin-key-revoke-v1\nrole=group\nkey="));
    assert_eq!(SignerRevocation::parse(&text).unwrap(), group);
    assert_ne!(
        group.signed_text().unwrap(),
        ends(Role::Payments).signed_text().unwrap()
    );
}

fn revocation_with_from(
    key: &crate::MemorySigner,
    from: i64,
    map: &crate::MemorySigner,
) -> Result<SignerRevocation, crate::IssueError> {
    SignerRevocation::issue(Role::Payments, key.key_id(), at(from), map_id("g1"), map)
}

/// The base64 text with one of the bits set that its last character has no byte for: 2,626 bytes end in one
/// byte of their own, so the last character before `==` carries two bits of it and four that mean nothing.
fn unused_bit_set(text: &str) -> String {
    let body = text.strip_suffix("==").unwrap();
    let (rest, last) = body.split_at(body.len() - 1);
    let next = match last {
        "A" => "B",
        "Q" => "R",
        "g" => "h",
        "w" => "x",
        other => panic!("{other} has unused bits set already"),
    };
    format!("{rest}{next}==")
}

/// K13: a table of malformed inputs, each refused with its own typed error. The first fourteen are the brief's
/// list; the rest are the other ways a text can be wrong.
#[test]
fn k13_strict_text() {
    let golden = Golden::new();
    let cert_text = golden.cert_text();
    let edited = |find: &str, replace: &str| replaced(&cert_text, find, replace);
    let key = key_text(&golden.cert.statement.key);
    let sig = signature_text(&golden.cert.sig);
    let sixty_five = "n".repeat(65);
    let swapped = edited(
        "not_before=1798761600\nnot_after=1830297600\n",
        "not_after=1830297600\nnot_before=1798761600\n",
    );
    let core = [
        (
            "unknown key",
            edited("name=payments-2027\n", "colour=blue\n"),
            TextError::UnknownKey,
        ),
        (
            "duplicate key",
            edited("generation=3\n", "generation=3\ngeneration=3\n"),
            TextError::DuplicateKey("generation"),
        ),
        (
            "keys out of order",
            swapped,
            TextError::OutOfOrder {
                expected: "not_before",
                found: "not_after",
            },
        ),
        (
            "missing sig",
            cert_text[..cert_text.find("sig=").unwrap()].to_owned(),
            TextError::MissingSig,
        ),
        (
            "text after sig",
            format!("{cert_text}extra=1\n"),
            TextError::TrailingText,
        ),
        ("CRLF", cert_text.replace('\n', "\r\n"), TextError::Crlf),
        (
            "NUL",
            edited("name=payments-2027", "name=payments\0-2027"),
            TextError::Nul,
        ),
        (
            "name of 65 bytes",
            edited("payments-2027", &sixty_five),
            TextError::Name(NameError::TooLong),
        ),
        (
            "generation=-1",
            edited("generation=3", "generation=-1"),
            TextError::BadNumber("generation"),
        ),
        (
            "not_after before not_before",
            edited(
                "not_before=1798761600\nnot_after=1830297600\n",
                "not_before=1830297600\nnot_after=1798761600\n",
            ),
            TextError::EmptyWindow,
        ),
        (
            "unknown role",
            edited("role=payments", "role=admin"),
            TextError::UnknownRole,
        ),
        (
            "non-canonical base64 (no padding)",
            edited(&key, key.trim_end_matches('=')),
            TextError::BadBase64("key"),
        ),
        (
            "a key that lacks its last byte",
            edited(&key, &odd_key(|bytes| bytes.truncate(2 + 2_623))),
            TextError::Key(BoundError::WrongLength {
                what: "SignerPublic",
                len: 2_623,
                want: 2_624,
            }),
        ),
        ("empty input", String::new(), TextError::Empty),
    ];
    assert_eq!(core.len(), 14);
    let kinds: HashSet<_> = core
        .iter()
        .map(|(_, _, e)| std::mem::discriminant(e))
        .collect();
    assert_eq!(kinds.len(), 14, "each of the fourteen has its own error");
    for (label, text, want) in &core {
        assert_eq!(Cert::parse(text).as_ref(), Err(want), "{label}");
    }

    let more = [
        (
            "no final newline",
            cert_text.trim_end_matches('\n').to_owned(),
            TextError::NoFinalNewline,
        ),
        (
            "another format line",
            edited("azlin-key-v1", "azlin-key-v2"),
            TextError::WrongFormat,
        ),
        (
            "a revocation is no certificate",
            golden.revocation_text(),
            TextError::WrongFormat,
        ),
        (
            "text longer than the limit",
            "a".repeat(MAX_TEXT.to_usize() + 1),
            TextError::TooLong,
        ),
        (
            "a key missing from the middle",
            edited("name=payments-2027\n", ""),
            TextError::MissingKey("name"),
        ),
        (
            "an empty line",
            edited("generation=3\n", "\ngeneration=3\n"),
            TextError::UnknownKey,
        ),
        (
            "a line without =",
            edited("generation=3\n", "generation\n"),
            TextError::UnknownKey,
        ),
        (
            "space before the =",
            edited("role=payments", "role =payments"),
            TextError::UnknownKey,
        ),
        (
            "space after the =",
            edited("role=payments", "role= payments"),
            TextError::UnknownRole,
        ),
        (
            "role in capitals",
            edited("role=payments", "role=Payments"),
            TextError::UnknownRole,
        ),
        (
            "generation with a leading zero",
            edited("generation=3", "generation=03"),
            TextError::BadNumber("generation"),
        ),
        (
            "generation with a plus sign",
            edited("generation=3", "generation=+3"),
            TextError::BadNumber("generation"),
        ),
        (
            "generation past u32",
            edited("generation=3", "generation=4294967296"),
            TextError::BadNumber("generation"),
        ),
        (
            "not_before past i64",
            edited("not_before=1798761600", "not_before=9223372036854775808"),
            TextError::BadNumber("not_before"),
        ),
        (
            "not_before negative",
            edited("not_before=1798761600", "not_before=-5"),
            TextError::BadNumber("not_before"),
        ),
        (
            "not_after as NONE",
            edited("not_after=1830297600", "not_after=NONE"),
            TextError::BadNumber("not_after"),
        ),
        (
            "not_after equal to not_before",
            edited("not_after=1830297600", "not_after=1798761600"),
            TextError::EmptyWindow,
        ),
        (
            "url-safe base64",
            edited(&key, &key.replace('+', "-")),
            TextError::BadBase64("key"),
        ),
        (
            "base64 with unused bits set",
            edited(&key, &unused_bit_set(&key)),
            TextError::BadBase64("key"),
        ),
        (
            "a key with one algorithm only",
            edited(
                &key,
                &odd_key(|bytes| {
                    // suite 1 signs with the classical algorithm alone
                    bytes.truncate(2 + 32);
                    bytes[..2].copy_from_slice(&1u16.to_be_bytes());
                }),
            ),
            TextError::Key(BoundError::UnknownSuite {
                what: "SignerPublic",
                suite: 1,
            }),
        ),
        (
            "the classical signature without the post-quantum one",
            edited(&sig, &b64(&half_of(&golden.cert.sig, 0))),
            TextError::Signature(SetError::Missing),
        ),
        (
            "the post-quantum signature without the classical one",
            edited(&sig, &b64(&half_of(&golden.cert.sig, 1))),
            TextError::Signature(SetError::Missing),
        ),
        (
            "a signature of 64 bytes, as before there were two",
            edited(&sig, &b64(&[9; 64])),
            TextError::Signature(SetError::Malformed),
        ),
        (
            "an empty name",
            edited("name=payments-2027", "name="),
            TextError::Name(NameError::Empty),
        ),
        (
            "a name with a leading space",
            edited("name=payments-2027", "name= payments-2027"),
            TextError::Name(NameError::EdgeSpace),
        ),
        (
            "a name outside ASCII",
            edited("name=payments-2027", "name=zahlungen-ü"),
            TextError::Name(NameError::NotPrintable),
        ),
        (
            "a voucher with a space",
            edited("voucher=g2", "voucher=g 2"),
            TextError::BadVoucher,
        ),
        (
            "an empty voucher",
            edited("voucher=g2", "voucher="),
            TextError::BadVoucher,
        ),
        (
            "two sig lines",
            format!(
                "{cert_text}{}",
                cert_text.lines().last().unwrap().to_owned() + "\n"
            ),
            TextError::TrailingText,
        ),
        (
            "an empty line after sig",
            format!("{cert_text}\n"),
            TextError::TrailingText,
        ),
    ];
    for (label, text, want) in &more {
        assert_eq!(Cert::parse(text).as_ref(), Err(want), "{label}");
    }

    // the same strictness for a revocation
    let revocation_text = golden.revocation_text();
    let id = key_id_text(&golden.revocation.key);
    let edited = |find: &str, replace: &str| replaced(&revocation_text, find, replace);
    let revocation_cases = [
        (
            "key id in capitals",
            edited(&id, &id.to_uppercase()),
            TextError::BadKeyId,
        ),
        (
            "key id of 95 digits",
            edited(&id, &id[1..]),
            TextError::BadKeyId,
        ),
        (
            "a certificate is no revocation",
            cert_text.clone(),
            TextError::WrongFormat,
        ),
        (
            "from negative",
            edited("from=1800000000", "from=-1"),
            TextError::BadNumber("from"),
        ),
        (
            "keys out of order",
            edited(
                &format!("key={id}\nfrom=1800000000\n"),
                &format!("from=1800000000\nkey={id}\n"),
            ),
            TextError::OutOfOrder {
                expected: "key",
                found: "from",
            },
        ),
        (
            "missing from",
            edited("from=1800000000\n", ""),
            TextError::MissingKey("from"),
        ),
        (
            "a key the revocation does not have",
            edited("voucher=g2\n", "voucher=g2\nname=x\n"),
            TextError::UnknownKey,
        ),
    ];
    for (label, text, want) in &revocation_cases {
        assert_eq!(SignerRevocation::parse(text).as_ref(), Err(want), "{label}");
    }
}

/// K13: the texts that ARE accepted are their own canonical spelling. 4,000 seeded single-edit mutations of the
/// two golden texts (a byte replaced, deleted, inserted, a line swapped): `parse` never panics, and when it
/// accepts a text, writing the value back gives that exact text.
#[test]
fn k13_every_accepted_text_is_its_own_canonical_spelling() {
    let golden = Golden::new();
    let (cert_text, revocation_text) = (golden.cert_text(), golden.revocation_text());
    let mut rng = super::Rng(0x4B31_3300_0000_0001);
    let mut accepted = 0;
    for case in 0..4_000u32 {
        let (source, is_cert) = if case % 2 == 0 {
            (&cert_text, true)
        } else {
            (&revocation_text, false)
        };
        let mut bytes = source.as_bytes().to_vec();
        let pos = rng.below(bytes.len() as u64) as usize;
        match rng.below(4) {
            0 => bytes[pos] = u8::try_from(0x20 + rng.below(0x5f)).unwrap(),
            1 => {
                bytes.remove(pos);
            }
            2 => bytes.insert(pos, b"0aA=+/ \n"[rng.below(8) as usize]),
            _ => {
                let to = rng.below(bytes.len() as u64) as usize;
                bytes.swap(pos, to);
            }
        }
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };
        if is_cert {
            if let Ok(parsed) = Cert::parse(&text) {
                accepted += 1;
                assert_eq!(parsed.to_text().unwrap(), text, "case {case}");
            }
        } else if let Ok(parsed) = SignerRevocation::parse(&text) {
            accepted += 1;
            assert_eq!(parsed.to_text().unwrap(), text, "case {case}");
        }
    }
    // the mutations that hit the signature, the key or the name still decode to another valid value
    assert!(accepted > 100, "{accepted} of 4000 mutations still decode");
}

/// K14: names are printable ASCII without spaces at the ends; 64 bytes pass and 65 fail.
#[test]
fn k14_names_are_printable_ascii_without_edge_spaces() {
    assert_eq!(MAX_NAME, 64);
    assert!(Name::new("a").is_ok());
    assert!(
        Name::new("ops laptop 2027").is_ok(),
        "inner spaces are fine"
    );
    assert!(
        Name::new("!~").is_ok(),
        "the whole printable range: 0x21 to 0x7e"
    );
    assert_eq!(Name::new(&"n".repeat(64)).unwrap().as_str(), "n".repeat(64));
    assert_eq!(Name::new(&"n".repeat(65)), Err(NameError::TooLong));
    assert_eq!(Name::new(""), Err(NameError::Empty));
    assert_eq!(Name::new(" a"), Err(NameError::EdgeSpace));
    assert_eq!(Name::new("a "), Err(NameError::EdgeSpace));
    assert_eq!(Name::new(" "), Err(NameError::EdgeSpace));
    for bad in [
        "tab\there",
        "line\nbreak",
        "nul\0nul",
        "del\u{7f}",
        "é",
        "名前",
        "\u{1b}[0m",
    ] {
        assert_eq!(Name::new(bad), Err(NameError::NotPrintable), "{bad:?}");
    }
    // the same limit through the text of a certificate: 64 bytes decode, 65 do not
    let sixty_four = "n".repeat(64);
    let map = signer(MAP);
    let ok = cert(
        statement(Role::Payments, 1, &signer(PAYMENTS), 1, None, &sixty_four),
        "g1",
        &map,
    );
    assert_eq!(Cert::parse(&ok.to_text().unwrap()).unwrap(), ok);
}

/// The value types have one spelling each: a text is accepted only when writing the value back gives it.
#[test]
fn k13_value_types_have_one_spelling() {
    let payments = signer(PAYMENTS);
    let key = payments.public_key();
    let text = key_text(key);
    assert_eq!(key_from_text(&text).as_ref(), Ok(key));
    assert_eq!(text.len(), 3_504);
    assert_eq!(
        key_from_text(text.trim_end_matches('=')),
        Err(IdError::Base64)
    );
    assert_eq!(key_from_text(&format!(" {text}")), Err(IdError::Base64));
    let no_key = BoundError::WrongLength {
        what: "SignerPublic",
        len: 0,
        want: 2,
    };
    assert_eq!(key_from_text(""), Err(IdError::Key(no_key)));

    let sig = signer(MAP).sign(&CERT_DOMAIN, b"m").unwrap();
    let text = signature_text(&sig);
    assert_eq!(signature_from_text(&text), Ok(sig.clone()));
    assert_eq!(text.len(), 6_356);
    assert_eq!(
        signature_from_text(&b64(&[1u8; 64])),
        Err(IdError::Signature(SetError::Malformed))
    );
    let longer = [sig.as_bytes(), &[0u8]].concat();
    assert!(matches!(
        signature_from_text(&b64(&longer)),
        Err(IdError::Signature(_))
    ));
    assert_eq!(SignatureSet::from_bytes(sig.as_bytes()), Ok(sig));

    let id = key.id();
    let text = key_id_text(&id);
    assert_eq!(text.len(), 96);
    assert_eq!(key_id_from_text(&text), Ok(id));
    assert_eq!(
        key_id_from_text(&text.to_uppercase()),
        Err(IdError::KeyIdHex)
    );
    assert_eq!(key_id_from_text("abc"), Err(IdError::KeyIdHex));
    assert_eq!(
        key_id_from_text(&format!("zz{}", &text[2..])),
        Err(IdError::KeyIdHex)
    );
    assert_eq!(
        key_id_from_text(&format!("{text}00")),
        Err(IdError::KeyIdHex)
    );
    assert_eq!(SignerId::from_bytes(*id.as_bytes()), id);
    assert_eq!(SignerPublic::from_bytes(&key.to_bytes()).unwrap().id(), id);

    assert!(MapKeyId::new("g1").is_ok());
    assert_eq!(MapKeyId::new("g12").unwrap().as_str(), "g12");
    assert!(MapKeyId::new(&"g".repeat(MAX_MAP_KEY_ID)).is_ok());
    let too_long = "g".repeat(MAX_MAP_KEY_ID + 1);
    for bad in ["", "g 1", "g\n1", "g\u{e9}", too_long.as_str()] {
        assert_eq!(MapKeyId::new(bad), Err(IdError::MapKeyId), "{bad:?}");
    }
}
