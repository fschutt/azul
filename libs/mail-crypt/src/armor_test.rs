use super::*;

const SMALL: &str =
    "-----BEGIN PGP MESSAGE-----\r\nVersion: x\r\nCharset: UTF-8\r\n\r\naGVsbG8g\r\nd29ybGQ=\r\n=abcd\r\n-----END PGP MESSAGE-----\r\n";

fn read(text: &str) -> Result<Vec<Block>, Error> {
    blocks(text.as_bytes(), &Limits::default())
}

#[test]
fn a_block_is_read_with_its_place() {
    let text = format!("Hello\r\n{SMALL}Bye\r\n");
    let found = read(&text).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].kind, Kind::Message);
    assert_eq!(found[0].data, b"hello world");
    assert_eq!(found[0].charset.as_deref(), Some("utf-8"));
    assert_eq!(&text[found[0].range.clone()], SMALL);
}

#[test]
fn what_is_written_is_read_again_for_every_length() {
    for len in [1usize, 2, 3, 47, 48, 49, 96, 1000] {
        let data: Vec<u8> = (0..len).map(|n| (n % 251) as u8 | 0x80).collect();
        let text = write(Kind::PublicKey, &data);
        assert!(text.lines().all(|line| line.len() <= 64), "{text}");
        assert!(!text.contains("Version") && text.matches("\r\n=").count() == 1, "{text}");
        assert_eq!(data_of(text.as_bytes(), Kind::PublicKey, &Limits::default()).unwrap(), data);
        assert!(data_of(text.as_bytes(), Kind::Message, &Limits::default()).is_err());
    }
}

#[test]
fn a_header_line_counts_only_at_the_start_of_a_line() {
    // rPGP before 0.22.1 reads the first one, GnuPG the second: two programs, two messages.
    let text = format!("junk {}{}", SMALL, SMALL.replace("aGVsbG8g", "b3RoZXIg"));
    let found = read(&text).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].data, b"other world");
    assert!(read("-----BEGIN PGP MESSAGE----- x\n\naGk=\n-----END PGP MESSAGE-----\n").unwrap().is_empty());
}

#[test]
fn broken_blocks_are_refused() {
    let cases = [
        ("no blank line", SMALL.replace("UTF-8\r\n\r\n", "UTF-8\r\n")),
        ("no footer", SMALL.replace("-----END PGP MESSAGE-----\r\n", "")),
        ("another footer", SMALL.replace("END PGP MESSAGE", "END PGP SIGNATURE")),
        ("a character that is no base64", SMALL.replace("aGVsbG8g", "aGVsb*8g")),
        ("data after the end", SMALL.replace("=abcd\r\n", "=abcd\r\naGVs\r\n")),
        ("padding in the middle", SMALL.replace("aGVsbG8g", "aGVsbG8=")),
        ("bits that say nothing", SMALL.replace("d29ybGQ=", "d29ybGR=")),
        ("no data", String::from("-----BEGIN PGP MESSAGE-----\n\n-----END PGP MESSAGE-----\n")),
        ("a header without a colon", SMALL.replace("Version: x", "Version x")),
        ("another block inside", SMALL.replace("d29ybGQ=\r\n", "-----BEGIN PGP MESSAGE-----\r\n")),
    ];
    for (what, text) in cases {
        assert!(matches!(read(&text), Err(Error::Malformed(_))), "{what}: {:?}", read(&text));
    }
}

#[test]
fn a_wrong_crc_is_no_reason_to_refuse() {
    // RFC 9580, section 6.1: data must not be rejected for its CRC.
    for crc in ["=0000\r\n", ""] {
        assert_eq!(read(&SMALL.replace("=abcd\r\n", crc)).unwrap()[0].data, b"hello world");
    }
}

#[test]
fn the_caps_hold() {
    let limits = Limits { armor_line: 100, armor_headers: 3, armor_blocks: 2, message: 4000, ..Limits::default() };
    let long = |line: usize| format!("-----BEGIN PGP MESSAGE-----\n\n{}\n-----END PGP MESSAGE-----\n", "A".repeat(line));
    assert!(blocks(long(100).as_bytes(), &limits).is_ok());
    assert!(matches!(blocks(long(104).as_bytes(), &limits), Err(Error::TooLarge { what: "armor-line", .. })));
    let headers = |n: usize| SMALL.replace("Version: x\r\n", &"X: y\r\n".repeat(n));
    assert!(blocks(headers(2).as_bytes(), &limits).is_ok());
    assert!(matches!(blocks(headers(3).as_bytes(), &limits), Err(Error::TooLarge { what: "armor-headers", .. })));
    assert!(blocks(SMALL.repeat(2).as_bytes(), &limits).is_ok());
    assert!(matches!(blocks(SMALL.repeat(3).as_bytes(), &limits), Err(Error::TooLarge { what: "armor-blocks", .. })));
    assert!(matches!(blocks(&[b'x'; 4001], &limits), Err(Error::TooLarge { what: "armor", .. })));
}

#[test]
fn a_text_with_very_many_dashes_is_read_in_one_pass() {
    // Quadratic reading would take minutes here.
    let text = "-----BEGIN PGP\n".repeat(400_000) + SMALL;
    let started = azul_storage::testing::Worked::new();
    assert_eq!(read(&text).unwrap().len(), 1);
    assert!(started.elapsed().as_secs() < 20);
}

/// The value of RFC 9580 for no data, and the common check value of this checksum.
#[test]
fn a_block_ends_with_its_checksum() {
    assert_eq!((checksum(b""), checksum(b"123456789")), (0xb704ce, 0x21cf02));
    let block = write(Kind::Signature, b"123456789");
    assert!(block.contains("\r\nMTIzNDU2Nzg5\r\n=Ic8C\r\n-----END PGP SIGNATURE-----"), "{block}");
    assert_eq!(data_of(block.as_bytes(), Kind::Signature, &Limits::default()).as_deref(), Ok(&b"123456789"[..]));
}
