//! K1 (golden text), K13 (strict text), K14 (names) and the value types' strict spellings.

use std::collections::HashSet;

use azlin_proto::{hex, sha256};

use super::{at, cert, map_id, revocation, signer, statement};
use crate::{
    Cert, IdError, KeyId, KeySigner, MapKeyId, Name, NameError, PublicKey, Revocation, Role,
    Signature, Statement, TextError, CERT_DOMAIN, MAX_MAP_KEY_ID, MAX_NAME, MAX_TEXT,
    REVOKE_DOMAIN,
};

const MAP: u8 = 0x6d;
const PAYMENTS: u8 = 0x70;
const OPERATOR: u8 = 0x6f;

/// The certificate of the K1 statement, vouched for by map key `g2` (seed byte 0x6d): every byte, including the
/// signature, computed by an independent Ed25519 (RFC 8032) over `azlin-key-v1 || 0x00 || the text above sig=`.
const GOLDEN_CERT: &str = concat!(
    "azlin-key-v1\n",
    "role=payments\n",
    "generation=3\n",
    "key=GSBMjDuoW6BZzRiskBe9AqGNpdEMaPt3mjS+Q+8Gd5E=\n",
    "not_before=1798761600\n",
    "not_after=1830297600\n",
    "name=payments-2027\n",
    "voucher=g2\n",
    "sig=Dy1oJ2GSo77mH9HxMfewb65xAh7jSfyLVQIiNJF2Z+K4oFneO/xUJBalMIL3gqP5spcbh+nFdkdSCoQnnFmEAg==\n",
);
const GOLDEN_CERT_SIGNED_SHA256: &str =
    "1605c7dd2830b29281cd925782d8150de85d3661c8b92a4d689d6202fd140e07";
const GOLDEN_CERT_SHA256: &str = "58db54de4c9bdce596624324eb02934c3beb46e308ec8bc26235ab439585b06b";

/// The revocation of that payments key from 1800000000, same map key, domain `azlin-key-revoke-v1`.
const GOLDEN_REVOCATION: &str = concat!(
    "azlin-key-revoke-v1\n",
    "role=payments\n",
    "key=81ebc23c5a9dd613\n",
    "from=1800000000\n",
    "voucher=g2\n",
    "sig=WZ740jG1JjXhkU+B7NBVfMB2Cr+1B5uP6dPbscHoBlZMv+OfCv0UHVZwrUrJ5l52/dA9dfCLmeCRkw0oavkhDA==\n",
);
const GOLDEN_REVOCATION_SHA256: &str =
    "82831cfcb2e0234bab71ca7cab75dbe639eef36beade59562714c19ce13026f4";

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

/// The golden certificate text with `find` (which must stand in it exactly once) replaced.
fn edited(find: &str, replace: &str) -> String {
    assert_eq!(GOLDEN_CERT.matches(find).count(), 1, "{find:?} stands once");
    GOLDEN_CERT.replacen(find, replace, 1)
}

/// K1: one fixed statement encodes to pinned bytes, and decoding gives the statement back; the golden bytes,
/// the keys and the signature were computed independently of this crate.
#[test]
fn k1_statement_text_is_canonical_and_golden() {
    let (map, pay, operator) = (signer(MAP), signer(PAYMENTS), signer(OPERATOR));
    // the keys and their ids, from the independent reference
    assert_eq!(
        map.public_key().to_b64(),
        "iyN9eI6Oqu9VDG0SWCP6RfH9X8KbLIi9+HERlHH8ExI="
    );
    assert_eq!(
        pay.public_key().to_b64(),
        "GSBMjDuoW6BZzRiskBe9AqGNpdEMaPt3mjS+Q+8Gd5E="
    );
    assert_eq!(pay.key_id().to_hex(), "81ebc23c5a9dd613");
    assert_eq!(operator.key_id().to_hex(), "e577275f191892ed");
    assert_eq!(pay.public_key().id(), pay.key_id());

    let issued = cert(golden_statement(), "g2", &map);
    let text = issued.to_text().unwrap();
    assert_eq!(text, GOLDEN_CERT, "the whole text, signature included");
    assert_eq!(hex(&sha256(text.as_bytes())), GOLDEN_CERT_SHA256);
    let signed = issued.signed_text().unwrap();
    assert_eq!(hex(&sha256(signed.as_bytes())), GOLDEN_CERT_SIGNED_SHA256);
    assert!(
        GOLDEN_CERT.starts_with(&signed) && GOLDEN_CERT[signed.len()..].starts_with("sig="),
        "the signed bytes are the text up to sig="
    );

    // parse(encode(x)) == x, and the one spelling
    let parsed = Cert::parse(GOLDEN_CERT).unwrap();
    assert_eq!(parsed, issued);
    assert_eq!(parsed.to_text().unwrap(), GOLDEN_CERT);

    // a window with no end is the word `none`, and round-trips too
    let open = Statement {
        not_after: None,
        ..golden_statement()
    };
    let open = cert(open, "g2", &map);
    let open_text = open.to_text().unwrap();
    assert!(open_text.contains("\nnot_after=none\n"), "{open_text}");
    assert_eq!(Cert::parse(&open_text).unwrap(), open);

    // the revocation
    let revoked = revocation(Role::Payments, &pay.key_id(), 1_800_000_000, "g2", &map);
    let revoked_text = revoked.to_text().unwrap();
    assert_eq!(revoked_text, GOLDEN_REVOCATION);
    assert_eq!(
        hex(&sha256(revoked_text.as_bytes())),
        GOLDEN_REVOCATION_SHA256
    );
    let parsed = Revocation::parse(GOLDEN_REVOCATION).unwrap();
    assert_eq!(parsed, revoked);
    assert_eq!(parsed.to_text().unwrap(), GOLDEN_REVOCATION);
    assert_ne!(CERT_DOMAIN, REVOKE_DOMAIN);
    assert!(GOLDEN_CERT.starts_with(&format!("{CERT_DOMAIN}\n")));
    assert!(GOLDEN_REVOCATION.starts_with(&format!("{REVOKE_DOMAIN}\n")));
}

/// A text that cannot exist: a statement whose window holds no second, or a negative time, has no text, and
/// nothing signs it.
#[test]
fn k1_a_statement_with_no_valid_text_has_none() {
    let map = signer(MAP);
    let pay = signer(PAYMENTS);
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
            sig: Signature::from_bytes([0; 64]),
        };
        assert_eq!(unsigned.to_text(), Err(want), "{label}: no text");
    }
    let negative = revocation_with_from(&pay, -1, &map);
    assert_eq!(negative, Err(TextError::BadNumber("from").into()));
}

fn revocation_with_from(
    key: &crate::MemorySigner,
    from: i64,
    map: &crate::MemorySigner,
) -> Result<Revocation, crate::IssueError> {
    Revocation::issue(Role::Payments, key.key_id(), at(from), map_id("g1"), map)
}

/// K13: a table of malformed inputs, each refused with its own typed error. The first fourteen are the brief's
/// list; the rest are the other ways a text can be wrong.
#[test]
fn k13_strict_text() {
    let sixty_five = "n".repeat(65);
    let key31 = azlin_proto::b64(&[9u8; 31]);
    let sig63 = azlin_proto::b64(&[9u8; 63]);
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
            GOLDEN_CERT[..GOLDEN_CERT.find("sig=").unwrap()].to_owned(),
            TextError::MissingSig,
        ),
        (
            "text after sig",
            format!("{GOLDEN_CERT}extra=1\n"),
            TextError::TrailingText,
        ),
        ("CRLF", GOLDEN_CERT.replace('\n', "\r\n"), TextError::Crlf),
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
            edited("Q+8Gd5E=", "Q+8Gd5E"),
            TextError::BadBase64("key"),
        ),
        (
            "a key of 31 bytes",
            edited("GSBMjDuoW6BZzRiskBe9AqGNpdEMaPt3mjS+Q+8Gd5E=", &key31),
            TextError::KeyLength { got: 31 },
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
            GOLDEN_CERT.trim_end_matches('\n').to_owned(),
            TextError::NoFinalNewline,
        ),
        (
            "another format line",
            edited("azlin-key-v1", "azlin-key-v2"),
            TextError::WrongFormat,
        ),
        (
            "a revocation is no certificate",
            GOLDEN_REVOCATION.to_owned(),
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
            edited("mjS+Q+8G", "mjS-Q-8G"),
            TextError::BadBase64("key"),
        ),
        (
            "base64 with unused bits set",
            edited("Q+8Gd5E=", "Q+8Gd5F="),
            TextError::BadBase64("key"),
        ),
        (
            "a signature of 63 bytes",
            edited(
                "Dy1oJ2GSo77mH9HxMfewb65xAh7jSfyLVQIiNJF2Z+K4oFneO/xUJBalMIL3gqP5spcbh+nFdkdSCoQnnFmEAg==",
                &sig63,
            ),
            TextError::SigLength { got: 63 },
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
            format!("{GOLDEN_CERT}{}", GOLDEN_CERT.lines().last().unwrap().to_owned() + "\n"),
            TextError::TrailingText,
        ),
        (
            "an empty line after sig",
            format!("{GOLDEN_CERT}\n"),
            TextError::TrailingText,
        ),
    ];
    for (label, text, want) in &more {
        assert_eq!(Cert::parse(text).as_ref(), Err(want), "{label}");
    }

    // the same strictness for a revocation
    let revocation_cases = [
        (
            "key id in capitals",
            GOLDEN_REVOCATION.replace("81ebc23c5a9dd613", "81EBC23C5A9DD613"),
            TextError::BadKeyId,
        ),
        (
            "key id of 15 digits",
            GOLDEN_REVOCATION.replace("81ebc23c5a9dd613", "81ebc23c5a9dd61"),
            TextError::BadKeyId,
        ),
        (
            "a certificate is no revocation",
            GOLDEN_CERT.to_owned(),
            TextError::WrongFormat,
        ),
        (
            "from negative",
            GOLDEN_REVOCATION.replace("from=1800000000", "from=-1"),
            TextError::BadNumber("from"),
        ),
        (
            "keys out of order",
            GOLDEN_REVOCATION.replace(
                "key=81ebc23c5a9dd613\nfrom=1800000000\n",
                "from=1800000000\nkey=81ebc23c5a9dd613\n",
            ),
            TextError::OutOfOrder {
                expected: "key",
                found: "from",
            },
        ),
        (
            "missing from",
            GOLDEN_REVOCATION.replace("from=1800000000\n", ""),
            TextError::MissingKey("from"),
        ),
        (
            "a key the revocation does not have",
            GOLDEN_REVOCATION.replace("voucher=g2\n", "voucher=g2\nname=x\n"),
            TextError::UnknownKey,
        ),
    ];
    for (label, text, want) in &revocation_cases {
        assert_eq!(Revocation::parse(text).as_ref(), Err(want), "{label}");
    }
}

/// K13: the texts that ARE accepted are their own canonical spelling. 4,000 seeded single-edit mutations of the
/// two golden texts (a byte replaced, deleted, inserted, a line swapped): `parse` never panics, and when it
/// accepts a text, writing the value back gives that exact text.
#[test]
fn k13_every_accepted_text_is_its_own_canonical_spelling() {
    let mut rng = super::Rng(0x4B31_3300_0000_0001);
    let mut accepted = 0;
    for case in 0..4_000u32 {
        let (source, is_cert) = if case % 2 == 0 {
            (GOLDEN_CERT, true)
        } else {
            (GOLDEN_REVOCATION, false)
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
        } else if let Ok(parsed) = Revocation::parse(&text) {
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
    let key = signer(PAYMENTS).public_key();
    assert_eq!(PublicKey::from_b64(&key.to_b64()), Ok(key));
    assert_eq!(key.to_b64().len(), 44);
    assert_eq!(
        PublicKey::from_b64(key.to_b64().trim_end_matches('=')),
        Err(IdError::Base64)
    );
    assert_eq!(
        PublicKey::from_b64(&format!(" {}", key.to_b64())),
        Err(IdError::Base64)
    );
    assert_eq!(
        PublicKey::from_b64(&azlin_proto::b64(&[1u8; 33])),
        Err(IdError::Length { got: 33 })
    );
    assert_eq!(PublicKey::from_b64(""), Err(IdError::Length { got: 0 }));

    let sig = signer(MAP).sign("d", b"m").unwrap();
    assert_eq!(Signature::from_b64(&sig.to_b64()), Ok(sig));
    assert_eq!(sig.to_b64().len(), 88);
    assert_eq!(
        Signature::from_b64(&azlin_proto::b64(&[1u8; 32])),
        Err(IdError::Length { got: 32 })
    );

    let id = key.id();
    assert_eq!(KeyId::from_hex(&id.to_hex()), Ok(id));
    assert_eq!(id.to_string(), id.to_hex());
    assert_eq!(
        KeyId::from_hex(&id.to_hex().to_uppercase()),
        Err(IdError::KeyIdHex)
    );
    assert_eq!(KeyId::from_hex("abc"), Err(IdError::KeyIdHex));
    assert_eq!(KeyId::from_hex("zz00000000000000"), Err(IdError::KeyIdHex));
    assert_eq!(
        KeyId::from_hex(&format!("{}00", id.to_hex())),
        Err(IdError::KeyIdHex)
    );
    assert_eq!(KeyId::from_bytes(*id.as_bytes()), id);
    // the id is the first 8 bytes of SHA-256 of the 32 key bytes (the independent reference says so too)
    assert_eq!(id.as_bytes()[..], sha256(key.as_bytes())[..8]);

    assert!(MapKeyId::new("g1").is_ok());
    assert_eq!(MapKeyId::new("g12").unwrap().as_str(), "g12");
    assert!(MapKeyId::new(&"g".repeat(MAX_MAP_KEY_ID)).is_ok());
    let too_long = "g".repeat(MAX_MAP_KEY_ID + 1);
    for bad in ["", "g 1", "g\n1", "g\u{e9}", too_long.as_str()] {
        assert_eq!(MapKeyId::new(bad), Err(IdError::MapKeyId), "{bad:?}");
    }
}
