//! S9B-17 `parse_token_is_strict` and the secrecy of the token types (QUALITY rule 26): the reader
//! of the text form, the one derivation of the hash, the render against an independent encoder.

use azlin_creds::FamilyToken;
use azlin_keys::Secret;
use azlin_regbase::{FamilyId, TokenHash};
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::session::token::{
    parse_token, token_hash, PresentedSecret, Token, TokenError, TOKEN_FAMILY_LEN, TOKEN_PREFIX,
    TOKEN_SECRET_LEN, TOKEN_TEXT_LEN,
};
use crate::testkit::SeededRng;

/// The URL-safe base64 alphabet, without padding.
const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// An encoder written here, independent of the one under test: three bytes to four characters, the
/// last group short.
fn b64url(bytes: &[u8]) -> String {
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let mut group = [0u8; 3];
        for (slot, byte) in group.iter_mut().zip(chunk) {
            *slot = *byte;
        }
        let n = (u32::from(group[0]) << 16) | (u32::from(group[1]) << 8) | u32::from(group[2]);
        let sextets = [(n >> 18) & 63, (n >> 12) & 63, (n >> 6) & 63, n & 63];
        let characters = match chunk.len() {
            3 => 4,
            2 => 3,
            _ => 2,
        };
        for sextet in sextets.iter().take(characters) {
            out.push(char::from(ALPHABET[*sextet as usize]));
        }
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The text of a token, built independently.
fn text_of(family: &FamilyId, secret: &[u8; 32]) -> String {
    format!("dt_{}.{}", family.to_hex(), b64url(secret))
}

/// `text` with the byte at `index` replaced.
fn with_byte(text: &str, index: usize, byte: u8) -> String {
    let mut bytes = text.as_bytes().to_vec();
    bytes[index] = byte;
    String::from_utf8(bytes).unwrap()
}

fn is_refused(text: &str) -> bool {
    matches!(parse_token(text), Err(TokenError::Malformed))
}

#[test]
fn the_constants_add_up() {
    assert_eq!(TOKEN_PREFIX, "dt_");
    assert_eq!(TOKEN_FAMILY_LEN, 32);
    assert_eq!(TOKEN_SECRET_LEN, 43);
    assert_eq!(TOKEN_TEXT_LEN, 79);
    let family = FamilyId::from_bytes([1; 16]);
    assert_eq!(text_of(&family, &[2; 32]).len(), TOKEN_TEXT_LEN);
}

/// S9B-17 `parse_token_is_strict`: a good token parses to its family and to the hash BLAKE3 gives
/// under `azlin-token-hash-v1` (computed here, not by the code under test); every other shape is
/// refused.
#[test]
fn s9b_17_parse_token_is_strict() {
    let family = FamilyId::from_bytes([0xab; 16]);
    let secret = [0x5c; 32];
    let good = text_of(&family, &secret);
    let (got_family, got_secret) = parse_token(&good).unwrap();
    assert_eq!(got_family, family);
    assert_eq!(
        token_hash(&got_secret),
        TokenHash::from_bytes(blake3::derive_key("azlin-token-hash-v1", &secret))
    );
    assert_eq!(TokenHash::DOMAIN, "azlin-token-hash-v1");

    let hex_family = family.to_hex();
    let cases: Vec<(&str, String)> = vec![
        ("empty", String::new()),
        ("only the prefix", "dt_".to_string()),
        ("no prefix", good[3..].to_string()),
        ("an upper-case prefix", good.replacen("dt_", "DT_", 1)),
        ("another prefix", good.replacen("dt_", "xt_", 1)),
        ("a dash for the underscore", good.replacen("dt_", "dt-", 1)),
        (
            "an upper-case family",
            good.replacen(&hex_family, &hex_family.to_uppercase(), 1),
        ),
        (
            "a family one digit short",
            good.replacen(&hex_family, &hex_family[1..], 1),
        ),
        (
            "a family one digit long",
            good.replacen(&hex_family, &format!("{hex_family}0"), 1),
        ),
        ("a non-hex digit in the family", with_byte(&good, 5, b'g')),
        (
            "a secret one character short",
            good[..good.len() - 1].to_string(),
        ),
        ("a secret one character long", format!("{good}A")),
        ("padding after the secret", format!("{good}=")),
        (
            "padding in place of the last character",
            with_byte(&good, good.len() - 1, b'='),
        ),
        ("a leading space", format!(" {good}")),
        ("a trailing newline", format!("{good}\n")),
        ("a trailing space", format!("{good} ")),
        ("a space in the family", with_byte(&good, 10, b' ')),
        ("a space in the secret", with_byte(&good, 60, b' ')),
        ("a NUL in the family", with_byte(&good, 10, 0)),
        ("a NUL in the secret", with_byte(&good, 60, 0)),
        (
            "a plus from the standard alphabet",
            with_byte(&good, 60, b'+'),
        ),
        (
            "a slash from the standard alphabet",
            with_byte(&good, 61, b'/'),
        ),
        ("no dot", good.replacen('.', "", 1)),
        ("a comma for the dot", good.replacen('.', ",", 1)),
        ("a second dot", good.replacen("dt_", "dt_.", 1)),
        ("a dot in the secret", with_byte(&good, 60, b'.')),
        (
            "a non-ASCII character in the secret",
            format!("{}é{}", &good[..60], &good[62..]),
        ),
        ("the family only", good[..3 + TOKEN_FAMILY_LEN].to_string()),
        (
            "the secret only",
            good[3 + TOKEN_FAMILY_LEN + 1..].to_string(),
        ),
        ("two tokens", format!("{good}{good}")),
    ];
    for (what, text) in &cases {
        assert!(is_refused(text), "{what}: {text:?}");
    }
}

/// One secret has one text: the last of the 43 characters carries four bits of the secret and two
/// spare bits that must be zero, so only 16 of the 64 characters end a token, and each round-trips.
#[test]
fn s9b_17_the_last_character_has_its_spare_bits_zero() {
    let family = FamilyId::from_bytes([0x44; 16]);
    let base = text_of(&family, &[0x77; 32]);
    let stem = &base[..base.len() - 1];
    let mut accepted = 0;
    for &character in ALPHABET {
        let text = format!("{stem}{}", char::from(character));
        if let Ok((got_family, got_secret)) = parse_token(&text) {
            accepted += 1;
            assert_eq!(got_family, family);
            assert_eq!(
                got_secret.text(&got_family).expose().as_slice(),
                text.as_bytes()
            );
            assert_eq!(sextet_of(character) & 3, 0, "{text}");
        } else {
            assert_ne!(sextet_of(character) & 3, 0, "{text}");
        }
    }
    assert_eq!(
        accepted, 16,
        "only the characters whose two low bits are zero end a token"
    );
}

fn sextet_of(character: u8) -> u8 {
    ALPHABET.iter().position(|c| *c == character).unwrap() as u8
}

/// S9B-17: ten thousand strings from the seeded generator (random ones, valid ones with one
/// character changed, inserted or deleted, and valid ones): every one is refused or round-trips to
/// exactly its own text, and the error is the same word for all of them (it carries nothing of the
/// input).
#[test]
fn s9b_17_ten_thousand_strings_are_refused_or_round_trip() {
    let mut rng = SeededRng::new(0x17);
    let pool: Vec<char> =
        "dt_.=+/-ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789 \n\u{0}é"
            .chars()
            .collect();
    let pick = |rng: &mut SeededRng| pool[rng.below(pool.len() as u64) as usize];
    let mut accepted = 0usize;
    let mut refused = 0usize;
    for n in 0..10_000u32 {
        let family = FamilyId::from_bytes(rng.bytes::<16>());
        let valid = text_of(&family, &rng.bytes::<32>());
        let candidate: String = match n % 4 {
            0 => {
                let len = rng.below(120) as usize;
                (0..len).map(|_| pick(&mut rng)).collect()
            }
            1 => {
                let mut chars: Vec<char> = valid.chars().collect();
                let at = rng.below(chars.len() as u64) as usize;
                chars[at] = pick(&mut rng);
                chars.into_iter().collect()
            }
            2 => {
                let mut chars: Vec<char> = valid.chars().collect();
                let at = rng.below(chars.len() as u64) as usize;
                if rng.below(2) == 0 {
                    chars.remove(at);
                } else {
                    chars.insert(at, pick(&mut rng));
                }
                chars.into_iter().collect()
            }
            _ => valid.clone(),
        };
        match parse_token(&candidate) {
            Ok((got_family, got_secret)) => {
                accepted += 1;
                assert_eq!(
                    got_secret.text(&got_family).expose().as_slice(),
                    candidate.as_bytes(),
                    "{candidate:?} parsed but does not render to itself"
                );
            }
            Err(error) => {
                refused += 1;
                assert_eq!(error.to_string(), "not a device token");
                assert_eq!(format!("{error:?}"), "Malformed");
            }
        }
        if n % 4 == 3 {
            assert!(parse_token(&valid).is_ok(), "{valid}");
        }
    }
    assert!(accepted >= 2_500, "{accepted} accepted");
    assert!(refused >= 5_000, "{refused} refused");
}

/// The render of the code under test is the independent encoder's, for a thousand random tokens, and
/// the text of the presented side is the same bytes.
#[test]
fn s9b_17_the_render_matches_an_independent_encoder() {
    let mut rng = SeededRng::new(0x1717);
    for _ in 0..1_000 {
        let family = FamilyId::from_bytes(rng.bytes::<16>());
        let secret = rng.bytes::<32>();
        let expected = text_of(&family, &secret);
        let token = Token::new(family, Secret::from_bytes(secret));
        assert_eq!(token.text().expose().as_slice(), expected.as_bytes());
        let (got_family, got_secret) = parse_token(&expected).unwrap();
        assert_eq!(got_family, family);
        assert_eq!(
            got_secret.text(&got_family).expose().as_slice(),
            expected.as_bytes()
        );
        assert_eq!(
            token_hash(&got_secret),
            TokenHash::of_secret(&Secret::<32>::from_bytes(secret))
        );
    }
}

/// The hash is the one derivation: BLAKE3 `derive_key` under the context `azlin-token-hash-v1`
/// (not the plain hash, not another context), and two secrets have two hashes.
#[test]
fn s9b_17_the_hash_is_the_one_derivation() {
    let family = FamilyId::from_bytes([3; 16]);
    let secret = [7u8; 32];
    let (_, presented) = parse_token(&text_of(&family, &secret)).unwrap();
    let hash = token_hash(&presented);
    assert_eq!(
        hash.as_bytes(),
        &blake3::derive_key("azlin-token-hash-v1", &secret)
    );
    assert_ne!(hash.as_bytes(), blake3::hash(&secret).as_bytes());
    assert_ne!(
        hash.as_bytes(),
        &blake3::derive_key("azlin-token-hash-v2", &secret)
    );
    let (_, other) = parse_token(&text_of(&family, &[8u8; 32])).unwrap();
    assert_ne!(token_hash(&other), hash);
}

/// QUALITY rule 26: no `Debug` of a token type prints a byte of the secret.
#[test]
fn s9b_17_a_token_prints_no_secret() {
    let family = FamilyId::from_bytes([0x61; 16]);
    let secret = [0x5c; 32];
    let token = Token::new(family, Secret::from_bytes(secret));
    let (_, presented) = parse_token(&text_of(&family, &secret)).unwrap();
    let shown = format!("{token:?} {token:#?} {presented:?} {presented:#?}");
    assert!(shown.contains("***"), "{shown}");
    for leak in [
        hex(&secret),
        b64url(&secret),
        format!("{secret:?}"),
        "92, 92".to_string(),
    ] {
        assert!(!shown.contains(&leak), "{leak} is in {shown}");
    }
}

/// The secret is wiped on request and on drop (the types are `ZeroizeOnDrop`: a probe the compiler
/// checks), and a presented secret that is zeroized renders as 43 zero characters.
#[test]
fn s9b_17_a_presented_secret_is_wiped() {
    fn wiped_on_drop<T: ZeroizeOnDrop>() {}
    wiped_on_drop::<PresentedSecret>();
    let family = FamilyId::from_bytes([1; 16]);
    let (got_family, mut presented) = parse_token(&text_of(&family, &[9; 32])).unwrap();
    assert_ne!(
        &presented.text(&got_family).expose()[TOKEN_TEXT_LEN - TOKEN_SECRET_LEN..],
        "A".repeat(TOKEN_SECRET_LEN).as_bytes()
    );
    presented.zeroize();
    assert_eq!(
        &presented.text(&got_family).expose()[TOKEN_TEXT_LEN - TOKEN_SECRET_LEN..],
        "A".repeat(TOKEN_SECRET_LEN).as_bytes()
    );
}

/// A token leaves as the frame of azlin-creds with its family and its secret moved, not copied.
#[test]
fn s9b_17_a_token_leaves_as_a_frame_token() {
    let family = FamilyId::from_bytes([0x71; 16]);
    let secret = [0x33; 32];
    let token = Token::new(family, Secret::from_bytes(secret));
    assert_eq!(token.family(), family);
    let wire: FamilyToken = token.into_family_token();
    assert_eq!(wire.family(), family);
    assert_eq!(wire.secret().expose(), &secret);
}
