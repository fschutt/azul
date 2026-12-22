use super::*;

const SIG: &str = "-----BEGIN PGP SIGNATURE-----\n\nc2ln\n-----END PGP SIGNATURE-----\n";
const MESSAGE: &str = "-----BEGIN PGP MESSAGE-----\n\nbXNn\n-----END PGP MESSAGE-----\n";

fn cut(text: &str) -> Vec<Piece> {
    pieces(text.as_bytes(), &Limits::default()).unwrap()
}

fn signed(body: &str) -> String {
    format!("-----BEGIN PGP SIGNED MESSAGE-----\nHash: SHA256\n\n{body}\n{SIG}")
}

fn the_signed(text: &str) -> Vec<u8> {
    match cut(text).remove(0) {
        Piece::Signed(s) => {
            assert_eq!(s.signature, b"sig");
            s.text
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_signed_text_is_unescaped_trimmed_and_has_cr_lf() {
    let text = the_signed(&signed("Hi  \t\n- - a list\n- -----BEGIN PGP MESSAGE-----\n\nend"));
    assert_eq!(text, b"Hi\r\n- a list\r\n-----BEGIN PGP MESSAGE-----\r\n\r\nend");
    assert_eq!(the_signed(&signed("a\r\nb\r")), b"a\r\nb");
}

#[test]
fn what_stands_around_a_signed_text_is_a_piece_of_its_own() {
    let got = cut(&format!("Please pay to X.\n{}\nSent from a phone\n", signed("Please pay to Y.")));
    assert_eq!(got.len(), 3);
    assert_eq!(got[0], Piece::Text(b"Please pay to X.\n".to_vec()));
    assert!(matches!(&got[1], Piece::Signed(s) if s.text == b"Please pay to Y."));
    assert_eq!(got[2], Piece::Text(b"\nSent from a phone\n".to_vec()));
}

#[test]
fn a_text_that_programs_read_differently_is_broken_not_signed() {
    let good = signed("text");
    let cases = [
        ("a header that is not signed", good.replace("Hash: SHA256\n", "Hash: SHA256\nComment: pay to X\n")),
        ("text in the Hash header", good.replace("Hash: SHA256\n", "Hash: SHA256; pay (to) X\n")),
        ("blanks for the empty line", good.replace("SHA256\n\n", "SHA256\n  \n\n")),
        ("a dash that is not escaped", good.replace("text\n", "-text\n")),
        ("a zero byte", good.replace("text\n", "te\0xt\n")),
        ("a CR inside a line", good.replace("text\n", "te\rxt\n")),
        ("a form feed", good.replace("text\n", "text\u{c}\n")),
        ("no signature", good.replace(SIG, "")),
        ("another block for the signature", good.replace("PGP SIGNATURE", "PGP MESSAGE")),
        ("a signature that is no base64", good.replace("c2ln", "c2!n")),
    ];
    for (what, text) in cases {
        assert!(matches!(cut(&text).as_slice(), [Piece::Broken(..)]), "{what}: {:?}", cut(&text));
    }
}

#[test]
fn messages_and_keys_are_found_and_a_lone_signature_is_text() {
    let key = MESSAGE.replace("PGP MESSAGE", "PGP PUBLIC KEY BLOCK");
    let got = cut(&format!("{MESSAGE}{key}{SIG}"));
    assert!(matches!(&got[..], [Piece::Message(m), Piece::Key(k), Piece::Text(t)] if m.data == b"msg" && k.data == b"msg" && t == SIG.as_bytes()));
    assert!(has_pgp(MESSAGE.as_bytes()) && has_pgp(signed("x").as_bytes()));
    assert!(!has_pgp(b"> -----BEGIN PGP MESSAGE-----\n"));
}

#[test]
fn a_plain_text_is_one_piece() {
    assert_eq!(cut("just\ntext\n"), [Piece::Text(b"just\ntext\n".to_vec())]);
    assert_eq!(cut(""), [Piece::Text(Vec::new())]);
}

#[test]
fn what_follows_a_broken_block_is_not_cut_further() {
    let got = cut(&format!("a\n{}{MESSAGE}", signed("-x")));
    assert!(matches!(&got[..], [Piece::Text(_), Piece::Broken(rest, _)] if rest.ends_with(MESSAGE.as_bytes())));
}

#[test]
fn what_stands_behind_too_many_blocks_is_shown_as_text() {
    let most = Limits::default().armor_blocks;
    let text = format!("{}\nthe end\n", format!("a letter\n{MESSAGE}").repeat(most + 3));
    let got = cut(&text);
    assert_eq!(got.iter().filter(|piece| matches!(piece, Piece::Message(_))).count(), most);
    assert!(matches!(got.last(), Some(Piece::Broken(rest, Error::TooLarge { .. })) if rest.starts_with(b"a letter\n-----BEGIN") && rest.ends_with(b"the end\n")), "{got:?}");
}
