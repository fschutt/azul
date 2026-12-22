use super::*;

fn limits() -> Limits {
    Limits::default()
}

/// A packet in the new form.
fn packet(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![0xc0 | tag, 255];
    out.extend_from_slice(&u32::try_from(body.len()).unwrap().to_be_bytes());
    out.extend_from_slice(body);
    out
}

fn key_body(version: u8, algorithm: u8, material: &[u8]) -> Vec<u8> {
    let mut body = vec![version, 0, 0, 0, 1, algorithm];
    if version == 6 {
        body.extend_from_slice(&[0, 0, 0, material.len() as u8]);
    }
    body.extend_from_slice(material);
    body
}

fn curve(oid: &[u8]) -> Vec<u8> {
    let mut out = vec![oid.len() as u8];
    out.extend_from_slice(oid);
    out.extend_from_slice(&[0, 9, 1, 1]);
    out
}

fn signature(kind: u8, algorithm: u8, hash: u8) -> Vec<u8> {
    packet(tag::SIGNATURE, &[4, kind, algorithm, hash, 0, 0, 0, 0, 1, 1])
}

fn good_key() -> Vec<u8> {
    packet(tag::PUBLIC_KEY, &key_body(4, 22, &curve(ED25519_OLD)))
}

#[test]
fn the_forms_of_a_length_are_read_and_the_doubtful_ones_refused() {
    let body = vec![7u8; 300];
    let cases = [
        [&[0x80 | 13 << 2 | 1, 1, 44][..], &body].concat(),
        [&[0x80 | 13 << 2 | 2, 0, 0, 1, 44][..], &body].concat(),
        [&[0xc0 | 13, 192, 108][..], &body].concat(),
        packet(13, &body),
    ];
    for data in &cases {
        let got = frame(data, &limits()).unwrap();
        assert_eq!((got.len(), got[0].tag, got[0].body.as_deref(), got[0].range.clone()), (1, 13, Some(&body[..]), 0..data.len()));
        assert_eq!(frame(&data[..data.len() - 1], &limits()), Err(BAD), "cut off");
    }
    for bad in
        [&[0x80 | 13 << 2 | 3, 1][..], &[13, 1, 1], &[0xc0, 1, 1], &[0xc0 | 13, 224, 1, 1, 2], &[0xc0 | 13], &[0xc0 | 13, 255, 255, 255, 255, 255, 1]]
    {
        assert_eq!(frame(bad, &limits()), Err(BAD), "{bad:?}");
    }
    // Pieces, as encrypted data has them.
    let pieces = [0xc0 | 18, 225, 1, 1, 224, 1, 1, 9];
    let got = frame(&pieces, &limits()).unwrap();
    assert_eq!((got.len(), got[0].body.as_deref(), got[0].range.clone()), (1, None, 0..8));
}

#[test]
fn only_the_algorithms_of_this_app_pass() {
    let good_ed = azul_crypto::compat::ed25519_from_seed(&[3; 32]).public();
    let small = {
        let mut p = [0u8; 32];
        p[0] = 1;
        p
    };
    let cases: Vec<(&str, u8, u8, Vec<u8>, bool)> = vec![
        ("RSA 2048", 4, 1, vec![8, 0, 0xff], true),
        ("RSA 1024", 4, 1, vec![4, 0, 0xff], false),
        ("RSA 16384", 4, 1, vec![64, 0, 0xff], false),
        ("Elgamal", 4, 16, vec![8, 0], false),
        ("DSA", 4, 17, vec![8, 0], false),
        ("ECDH P-256", 4, 18, curve(CURVES[0].0), true),
        ("ECDSA P-521", 4, 19, curve(CURVES[2].0), true),
        ("ECDSA secp256k1", 4, 19, curve(&[0x2b, 0x81, 0x04, 0x00, 0x0a]), false),
        ("ECDSA on Curve25519", 4, 19, curve(CV25519_OLD), false),
        ("ECDH on Curve25519", 4, 18, curve(CV25519_OLD), true),
        ("EdDSA", 4, 22, curve(ED25519_OLD), true),
        ("EdDSA on Ed448", 4, 22, curve(&[0x2b, 0x65, 0x71]), false),
        ("X25519", 6, 25, [9u8; 32].to_vec(), true),
        ("X25519 of small order", 6, 25, vec![0; 32], false),
        ("X448", 6, 26, vec![9; 56], false),
        ("Ed25519", 6, 27, good_ed.to_vec(), true),
        ("Ed25519 of small order", 6, 27, small.to_vec(), false),
        ("Ed448", 6, 28, vec![9; 57], false),
        ("version 3", 3, 1, vec![8, 0], false),
        ("version 5 of GnuPG", 5, 22, curve(ED25519_OLD), false),
        ("post-quantum", 6, 35, vec![9; 32], false),
    ];
    for (what, version, algorithm, material, passes) in cases {
        let data = packet(tag::PUBLIC_KEY, &key_body(version, algorithm, &material));
        let got = keys(&data, false, &limits());
        assert_eq!(got.is_ok(), passes, "{what}: {got:?}");
    }
}

#[test]
fn a_bad_subkey_goes_with_its_signatures_and_the_key_stays() {
    let bad_sub = packet(tag::PUBLIC_SUBKEY, &key_body(4, 26, &[1; 56]));
    let good_sub = packet(tag::PUBLIC_SUBKEY, &key_body(4, 18, &curve(CV25519_OLD)));
    let uid = packet(tag::USER_ID, b"Ada <ada@example.org>");
    let data = [
        good_key(),
        signature(0x1f, 22, 10),
        uid.clone(),
        signature(0x13, 22, 2),  // SHA-1
        signature(0x13, 22, 1),  // MD5
        signature(0x13, 17, 10), // by DSA
        signature(0x13, 22, 10),
        packet(tag::USER_ATTRIBUTE, b"picture"),
        signature(0x13, 22, 10),
        bad_sub,
        signature(0x18, 22, 10),
        good_sub.clone(),
        signature(0x18, 22, 10),
        packet(tag::TRUST, b"x"),
    ]
    .concat();
    let want = [good_key(), signature(0x1f, 22, 10), uid, signature(0x13, 22, 10), good_sub, signature(0x18, 22, 10)].concat();
    assert_eq!(keys(&data, false, &limits()).unwrap(), [want]);
}

#[test]
fn a_revocation_over_sha_1_still_counts_and_one_over_md5_does_not() {
    for (kind, hash, there) in [(0x20, 2, true), (0x28, 2, true), (0x30, 2, true), (0x20, 1, false), (0x20, 3, false), (0x1f, 2, false)] {
        let got = keys(&[good_key(), signature(kind, 22, hash)].concat(), false, &limits()).unwrap();
        assert_eq!(got[0].len() > good_key().len(), there, "{kind:#x} {hash}");
    }
}

#[test]
fn several_keys_are_kept_apart_and_a_bad_one_takes_nothing_along() {
    let bad = packet(tag::PUBLIC_KEY, &key_body(4, 17, &[8, 0]));
    let uid = |t: &str| packet(tag::USER_ID, t.as_bytes());
    let data = [good_key(), uid("a"), bad, uid("b"), signature(0x13, 22, 10), good_key(), uid("c")].concat();
    assert_eq!(keys(&data, false, &limits()).unwrap(), [[good_key(), uid("a")].concat(), [good_key(), uid("c")].concat()]);
}

#[test]
fn what_is_no_key_is_refused() {
    let secret = packet(tag::SECRET_KEY, &key_body(4, 22, &curve(ED25519_OLD)));
    assert_eq!(keys(&secret, false, &limits()), Err(Error::Refused("secret-key")));
    assert!(keys(&secret, true, &limits()).is_ok());
    assert_eq!(keys(&packet(tag::USER_ID, b"x"), false, &limits()), Err(BAD));
    assert_eq!(keys(&[good_key(), packet(tag::PROTECTED, b"x")].concat(), false, &limits()), Err(BAD));
    assert_eq!(keys(b"", false, &limits()), Err(Error::Malformed("no-key")));
    let few = Limits { keys_in_file: 2, packets: 5, ..limits() };
    assert!(matches!(keys(&good_key().repeat(3), false, &few), Err(Error::TooLarge { what: "keys", .. })));
    assert!(matches!(keys(&[good_key(), signature(0x1f, 22, 10).repeat(5)].concat(), false, &few), Err(Error::TooLarge { what: "packets", .. })));
}

#[test]
fn signatures_are_sorted_by_their_look() {
    let data = [
        signature(0, 22, 10),
        signature(0, 22, 2),
        signature(0, 17, 8),
        packet(tag::SIGNATURE, &[&[3, 5, 0][..], &[0; 13], &[1, 2, 3]].concat()),
        packet(tag::SIGNATURE, &[5, 0, 22, 10]),
        packet(tag::SIGNATURE, &[]),
    ]
    .concat();
    let looks: Vec<Look> = signatures(&data, &limits()).unwrap().into_iter().map(|(_, look)| look).collect();
    assert_eq!(looks, [Look::Passes, Look::WeakHash, Look::Unsupported, Look::WeakHash, Look::Unsupported, Look::Unsupported]);
    assert!(signatures(&good_key(), &limits()).is_err() && signatures(b"", &limits()).is_err());
    assert!(matches!(signatures(&signature(0, 22, 10).repeat(17), &limits()), Err(Error::TooLarge { .. })));
}

fn session_key(id: [u8; 8], algorithm: u8) -> Vec<u8> {
    packet(tag::ENCRYPTED_KEY, &[&[3][..], &id, &[algorithm, 1, 2, 3]].concat())
}

#[test]
fn an_encrypted_message_names_its_recipients() {
    let data = packet(tag::PROTECTED, &[1, 2, 3]);
    let v6 = packet(tag::ENCRYPTED_KEY, &[&[6, 33, 6][..], &[7; 32], &[25, 1]].concat());
    let message = [
        packet(tag::MARKER, b"PGP"),
        session_key([1; 8], 18),
        session_key([0; 8], 1),
        session_key([2; 8], 16),
        v6.clone(),
        packet(tag::PASSWORD_KEY, &[4]),
        data.clone(),
    ]
    .concat();
    let got = sealed(&message, &limits()).unwrap();
    assert_eq!(got.recipients, Recipients { ids: vec![KeyId([1; 8]), KeyId([2; 8]), KeyId([7; 8])], hidden: 1 });
    assert_eq!(got.data, [session_key([1; 8], 18), session_key([0; 8], 1), v6, data].concat(), "Elgamal and the password are left out");
}

#[test]
fn data_without_integrity_and_data_with_a_tail_are_refused() {
    let key = session_key([1; 8], 18);
    assert_eq!(sealed(&[key.clone(), packet(tag::UNPROTECTED, b"x")].concat(), &limits()), Err(Error::Refused("no-integrity")));
    assert_eq!(sealed(&[key.clone(), packet(tag::PROTECTED, b"x"), packet(tag::PROTECTED, b"y")].concat(), &limits()), Err(BAD));
    assert_eq!(sealed(&[key.clone(), packet(11, b"b\0\0\0\0\0hello")].concat(), &limits()), Err(BAD));
    assert_eq!(sealed(&key, &limits()), Err(Error::Malformed("not-encrypted")));
    let few = Limits { recipients: 2, ..limits() };
    assert!(matches!(sealed(&[key.repeat(3), packet(tag::PROTECTED, b"x")].concat(), &few), Err(Error::TooLarge { what: "recipients", .. })));
}

// ==== inside an encrypted message ====

const NOTICE: [u8; 13] = [3, 0, 10, 22, 1, 2, 3, 4, 5, 6, 7, 8, 1];

fn literal(text: &[u8]) -> Vec<u8> {
    packet(tag::LITERAL, &[b"b\x01n\0\0\0\0", text].concat())
}

fn deflated(data: &[u8]) -> Vec<u8> {
    use std::io::Write as _;
    let mut zlib = flate2::write::ZlibEncoder::new(vec![2u8], flate2::Compression::best());
    zlib.write_all(data).unwrap();
    packet(tag::COMPRESSED, &zlib.finish().unwrap())
}

fn read_inside(data: &[u8], largest: usize) -> Result<(Vec<u8>, Vec<Look>), Error> {
    inside(Zeroizing::new(data.to_vec()), largest, &limits()).map(|i| (i.text.to_vec(), i.signatures.iter().map(|s| s.1).collect()))
}

#[test]
fn inside_a_message_is_one_text_with_its_signatures() {
    let (notice, good) = (packet(tag::ONE_PASS, &NOTICE), signature(0, 22, 10));
    let signed = [&notice[..], &literal(b"hello"), &good].concat();
    let hello = b"hello".to_vec();
    assert_eq!(read_inside(&literal(b"hello"), 100), Ok((hello.clone(), vec![])));
    assert_eq!(read_inside(&signed, 100), Ok((hello.clone(), vec![Look::Passes])));
    assert_eq!(read_inside(&deflated(&signed), 1000), Ok((hello.clone(), vec![Look::Passes])));
    // The old form: the signature stands in front, unannounced.
    assert_eq!(read_inside(&[&good[..], &literal(b"hello")].concat(), 100), Ok((hello.clone(), vec![Look::Passes])));
    for (hash, look) in [(1, Look::WeakHash), (2, Look::WeakHash), (3, Look::WeakHash), (99, Look::Unsupported)] {
        let weak = [&notice[..], &literal(b"hello"), &signature(0, 22, hash)].concat();
        assert_eq!(read_inside(&weak, 100), Ok((hello.clone(), vec![look])), "{hash}");
    }
    let bad = [
        ("nothing", Vec::new()),
        ("no text", good.clone()),
        ("two texts", [literal(b"a"), literal(b"b")].concat()),
        ("an announced signature that is missing", [&notice[..], &literal(b"a")].concat()),
        ("a signature nobody announced", [&literal(b"a")[..], &good].concat()),
        ("a text behind compressed data", [&deflated(&literal(b"a"))[..], &literal(b"b")].concat()),
        ("a key", [&good_key()[..], &literal(b"a")].concat()),
    ];
    for (what, data) in bad {
        assert!(matches!(read_inside(&data, 1000), Err(Error::Malformed(_))), "{what}");
    }
    for tag in [tag::PROTECTED, tag::GNUPG_AEAD, tag::UNPROTECTED, tag::ENCRYPTED_KEY, tag::PASSWORD_KEY] {
        assert_eq!(read_inside(&deflated(&packet(tag, &[1; 40])), 1000), Err(Error::Refused("encrypted-twice")), "{tag}");
    }
}

#[test]
fn a_text_in_pieces_or_without_a_length_is_read_inside_only() {
    // Two pieces of 512 and 1 bytes and an end of 3 bytes.
    let head = b"b\0\0\0\0\0";
    let text: Vec<u8> = (0..510u16).map(|n| n as u8).collect();
    let whole = [&head[..], &text].concat();
    let pieces = [&[0xc0 | tag::LITERAL, 0xe9][..], &whole[..512], &[0xe0], &whole[512..513], &[3], &whole[513..]].concat();
    assert_eq!(read_inside(&pieces, 1000), Ok((text.clone(), vec![])));
    let endless = [&[0x80 | tag::LITERAL << 2 | 3][..], &whole].concat();
    assert_eq!(read_inside(&endless, 1000), Ok((text, vec![])));
    for data in [pieces, endless] {
        assert!(frame(&data, &limits()).is_err(), "outside its end would be a matter of taste");
    }
    // A signature has a length.
    assert!(read_inside(&[0xc0 | tag::SIGNATURE, 0xe0, 4, 1, 0], 100).is_err());
}

#[test]
fn every_unpacked_byte_counts() {
    let too_large = |got: Result<(Vec<u8>, Vec<Look>), Error>, wanted: &str| matches!(got, Err(Error::TooLarge { what, .. }) if what == wanted);
    // Not the text: a signature packet that nobody knows, a marker, a file name.
    let zeros = vec![0u8; 3_000_000];
    for tag in [tag::SIGNATURE, tag::MARKER, 60] {
        let bomb = deflated(&deflated(&[&packet(tag, &zeros)[..], &literal(b"hello")].concat()));
        assert!(bomb.len() < 1000, "{}", bomb.len());
        assert!(too_large(read_inside(&bomb, 1_000_000), "plain"), "{tag}");
    }
    // The layers together: each is below the cap, their sum is not.
    let once = deflated(&(0..2000u32).flat_map(|n| (n.wrapping_mul(2_654_435_761)).to_be_bytes()).collect::<Vec<u8>>());
    let layers = deflated(&packet(tag::COMPRESSED, &[&[0u8][..], &literal(&once)].concat()));
    let sizes = once.len();
    assert!(read_inside(&layers, sizes * 4).is_ok());
    assert!(too_large(read_inside(&layers, sizes + 100), "plain"));
    // A signature is small, and there are few.
    let large = [&packet(tag::SIGNATURE, &vec![4; SIGNATURE_MAX + 1])[..], &literal(b"x")].concat();
    assert!(too_large(read_inside(&large, 1_000_000), "signature"));
    let many = [signature(0, 22, 10).repeat(limits().signatures + 1), literal(b"x")].concat();
    assert!(too_large(read_inside(&many, 1_000_000), "signatures"));
    let deep = (0..=limits().nesting).fold(literal(b"x"), |data, _| deflated(&data));
    assert!(too_large(read_inside(&deep, 1_000_000), "nesting"));
    assert!(too_large(read_inside(&literal(&[7; 101]), 100), "plain") && read_inside(&literal(&[7; 100]), 100).is_ok());
}

#[test]
fn broken_and_unknown_compression_is_refused() {
    let whole = deflated(&literal(&[7; 5000]));
    let body = &whole[6..];
    assert!(matches!(read_inside(&packet(tag::COMPRESSED, &body[..body.len() / 2]), 10_000), Err(Error::Malformed("compression"))));
    assert!(matches!(read_inside(&packet(tag::COMPRESSED, &[]), 100), Err(Error::Malformed("compression"))));
    assert_eq!(read_inside(&packet(tag::COMPRESSED, &[3, 1, 2]), 100), Err(Error::Refused("compression")), "bzip2");
}

/// The text is not copied and its buffer is no larger than what may come out: a mail of 3 MB held 805 MB before.
#[test]
fn the_text_is_held_once() {
    let text = vec![b'x'; 3_000_000];
    let largest = 3_100_000;
    let whole = literal(&text);
    for data in [whole.clone(), deflated(&whole), deflated(&deflated(&whole))] {
        // Both layers together have to stay below the cap.
        let largest = if data.len() > text.len() { largest } else { largest + whole.len() / 100 };
        let read = inside(Zeroizing::new(data), largest, &limits()).unwrap();
        assert!(*read.text == text);
        assert!(read.text.capacity() <= largest + 1, "{}", read.text.capacity());
    }
    // In pieces, as GnuPG writes a text whose length it does not know.
    let body = &whole[whole.len() - text.len() - 7..];
    let mut pieces = vec![0xc0 | 11];
    for piece in body.chunks(1 << 13) {
        if piece.len() == 1 << 13 {
            pieces.push(0xe0 | 13);
        } else {
            pieces.push(0xff);
            pieces.extend_from_slice(&u32::try_from(piece.len()).unwrap().to_be_bytes());
        }
        pieces.extend_from_slice(piece);
    }
    let read = inside(Zeroizing::new(pieces), largest, &limits()).unwrap();
    assert!(*read.text == text && read.text.capacity() == body.len());
}
