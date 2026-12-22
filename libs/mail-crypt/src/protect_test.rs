use super::*;
use crate::text::crlf;

fn message() -> Vec<u8> {
    crlf(
        b"Date: Mon, 21 Dec 2026 20:00:00 +0000\nFrom: Ada <ada@example.org>\nTo: Ben <ben@example.org>,\n cleo@example.org\n\
Bcc: dan@example.org\nSubject: Secret plan\nMessage-ID: <1@example.org>\nUser-Agent: AzMail\nX-Note: tell nobody\n\
MIME-Version: 1.0\nContent-Type: text/plain; charset=utf-8\nContent-Transfer-Encoding: 7bit\n\nthe body\n",
    )
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[test]
fn an_encrypted_message_shows_only_what_delivery_needs() {
    let out = protect(&message(), Mode::Cipher, &[], &Limits::default()).unwrap();
    let outside = text(&out.outside);
    assert_eq!(
        outside,
        text(&crlf(b"Date: Mon, 21 Dec 2026 20:00:00 +0000\nFrom: Ada <ada@example.org>\nTo: Ben <ben@example.org>,\n cleo@example.org\nMessage-ID: <1@example.org>\nSubject: ...\n"))
    );
    let inside = text(&out.payload);
    for line in [
        "Subject: Secret plan\r\n",
        "X-Note: tell nobody\r\n",
        "HP-Outer: Subject: ...\r\n",
        "HP-Outer: From: Ada <ada@example.org>\r\n",
        "Content-Type: text/plain; charset=utf-8;\r\n protected-headers=\"v1\"; hp=\"cipher\"\r\n",
    ] {
        assert!(inside.contains(line), "{line} in {inside}");
    }
    assert!(inside.ends_with("\r\n\r\nthe body\r\n"));
    // Bcc is nowhere, not even inside: the other recipients read the inside.
    assert!(!inside.contains("dan@") && !outside.contains("dan@"));
}

#[test]
fn a_kept_copy_hides_its_recipients_and_keeps_bcc_inside() {
    let out = protect(&message(), Mode::Kept, &[], &Limits::default()).unwrap();
    let outside = text(&out.outside);
    for hidden in ["ben@", "cleo@", "dan@", "Secret", "nobody", "AzMail"] {
        assert!(!outside.contains(hidden), "{hidden} in {outside}");
    }
    assert!(text(&out.payload).contains("Bcc: dan@example.org\r\n"));
}

#[test]
fn a_signed_message_hides_nothing_but_bcc() {
    let out = protect(&message(), Mode::Clear, &[], &Limits::default()).unwrap();
    assert!(text(&out.outside).contains("Subject: Secret plan\r\n"));
    assert!(!text(&out.outside).contains("dan@") && !text(&out.payload).contains("dan@"));
    assert!(text(&out.payload).contains("hp=\"clear\"") && !text(&out.payload).contains("HP-Outer"));
}

#[test]
fn a_field_for_the_inside_cannot_break_its_line() {
    let ok = protect(&message(), Mode::Cipher, &["Autocrypt-Gossip: addr=b".into()], &Limits::default()).unwrap();
    assert!(text(&ok.payload).contains("\r\nAutocrypt-Gossip: addr=b\r\n"));
    assert!(protect(&message(), Mode::Cipher, &["A: b\r\n\r\nbody".into()], &Limits::default()).is_err());
}

#[test]
fn the_shown_message_takes_the_subject_from_inside_and_the_sender_from_outside() {
    let limits = Limits::default();
    let cut = protect(&message(), Mode::Cipher, &[], &limits).unwrap();
    let outer_text = [&cut.outside[..], b"Autocrypt: x\r\nContent-Type: multipart/encrypted\r\n\r\n"].concat();
    let outer = Entity::parse(&outer_text, &limits).unwrap();
    let payload = text(&cut.payload).replace("\r\nFrom: Ada <ada@example.org>", "\r\nFrom: Eve <eve@example.org>");
    let part = Entity::parse(payload.as_bytes(), &limits).unwrap();
    assert!(has_protected_fields(&part));
    let shown = text(&as_message(&outer, &part, true));
    assert_eq!(shown.matches("Subject:").count(), 1, "{shown}");
    assert!(shown.contains("Subject: Secret plan\r\n") && shown.contains("From: Ada <ada@example.org>\r\n"));
    for absent in ["eve@", "HP-Outer", "Autocrypt", "multipart/encrypted", "X-Note"] {
        assert!(!shown.contains(absent), "{absent} in {shown}");
    }
    // A part that does not say that its fields count is not believed.
    let shown = text(&as_message(&outer, &part, false));
    assert!(shown.contains("Subject: ...\r\n") && !shown.contains("Secret plan"));
}

#[test]
fn an_answer_in_the_clear_to_a_protected_message_is_a_leak() {
    assert!(subject_would_leak(true, false));
    assert!(!subject_would_leak(true, true) && !subject_would_leak(false, false));
}

/// Programs overlook blanks and control characters in a name, so such a field could say how the signed text is read.
#[test]
fn a_field_outside_with_a_doubtful_name_is_left_out() {
    let part = b"Content-Type: text/plain\r\n\r\nPay 10 =\r\n000 to Ben\r\n";
    let limits = Limits::default();
    for name in [
        "Con tent-Transfer-Encoding",
        "\u{c}Content-Transfer-Encoding",
        "Con\0tent-Type",
        "Content-Type ",
        "Fr om",
        "Con\ttent-Type",
        "S\u{fc}bject",
        "",
    ] {
        let outer = format!("From: ada@example.org\r\n{name}: quoted-printable\r\nX-Note: kept\r\nSubject: Hi\r\n\r\n");
        let (outer, part) = (Entity::parse(outer.as_bytes(), &limits).unwrap(), Entity::parse(part, &limits).unwrap());
        for inside in [true, false] {
            assert_eq!(
                text(&as_message(&outer, &part, inside)),
                "From: ada@example.org\r\nX-Note: kept\r\nSubject: Hi\r\nMIME-Version: 1.0\r\nContent-Type: text/plain\r\n\r\nPay 10 =\r\n000 to Ben\r\n",
                "{name:?}"
            );
        }
    }
}
