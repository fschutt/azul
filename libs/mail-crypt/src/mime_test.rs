use super::*;

fn limits() -> Limits {
    Limits::default()
}

fn entity(raw: &[u8]) -> Entity<'_> {
    Entity::parse(raw, &limits()).unwrap()
}

#[test]
fn fields_keep_their_bytes_and_unfold_their_value() {
    let e = entity(b"Subject: a\r\n  long\r\n\tone\r\nX-Empty:\r\nno colon here\r\nTo : b\r\n\r\nbody\r\n");
    assert_eq!(e.fields.len(), 3);
    assert_eq!(e.fields[0].raw, b"Subject: a\r\n  long\r\n\tone\r\n");
    assert_eq!(e.fields[0].value(), "a  long\tone");
    assert_eq!(e.one("x-empty").unwrap().unwrap().value(), "");
    assert_eq!(e.one("to").unwrap().unwrap().value(), "b");
    assert_eq!(e.body, b"body\r\n");
}

#[test]
fn an_entity_may_have_no_header_or_no_body() {
    assert_eq!(entity(b"\r\nbody").body, b"body");
    assert!(entity(b"\r\nbody").fields.is_empty());
    assert_eq!(entity(b"A: b\r\n").body, b"");
    assert_eq!(entity(b"A: b").fields.len(), 1);
    assert_eq!(entity(b"").content_type().unwrap().kind, "text/plain");
}

#[test]
fn a_content_type_is_read_with_quotes_comments_and_case() {
    let ct =
        ContentType::parse(" Multipart/Signed (a; \\) comment) ; MICALG=pgp-sha256;\tprotocol=\"application/pgp-signature\"; boundary=\"a\\\"b;c\";")
            .unwrap();
    assert_eq!(ct.kind, "multipart/signed");
    assert_eq!(ct.param("micalg"), Some("pgp-sha256"));
    assert!(ct.param_is("protocol", "APPLICATION/pgp-signature"));
    assert_eq!(ct.param("boundary"), Some("a\"b;c"));
}

#[test]
fn a_doubtful_content_type_is_refused() {
    for bad in ["", "; x=1", "a/b; x", "a/b; x=\"open", "a/b; x=1; X=2", "a/b (open", "a/b x=1", "a/b; =1"] {
        assert!(ContentType::parse(bad).is_err(), "{bad}");
    }
    assert!(entity(b"Content-Type: a/b\r\nContent-Type: c/d\r\n\r\n").content_type().is_err());
}

#[test]
fn the_parts_have_the_bytes_a_signature_covers() {
    let body = b"preamble\r\n--b\r\nA: 1\r\n\r\none\r\n\r\n--b  \r\n--bb\r\n--b x\r\ntwo--b\r\n--b--\r\nepilogue\r\n--b\r\n";
    let parts = split(body, "b", &limits()).unwrap();
    assert_eq!(parts, [&b"A: 1\r\n\r\none\r\n"[..], b"--bb\r\n--b x\r\ntwo--b"]);
    // An empty part, and a part that is cut off.
    assert_eq!(split(b"--b\r\n--b\r\nx", "b", &limits()).unwrap(), [&b""[..], b"x"]);
}

#[test]
fn a_body_without_its_boundary_is_no_multipart() {
    assert!(split(b"nothing\r\n", "b", &limits()).is_err());
    assert!(split(b"--b--\r\n", "b", &limits()).is_err());
    for bad in ["", "b ", "b\u{1}", &"x".repeat(201)] {
        assert!(split(b"--b\r\nx\r\n--b--", bad, &limits()).is_err(), "{bad:?}");
    }
}

#[test]
fn transfer_encodings_come_off() {
    assert_eq!(entity(b"Content-Transfer-Encoding: BASE64\r\n\r\naGk\r\nh\r\n").decoded().unwrap(), b"hi!");
    assert_eq!(entity(b"Content-Transfer-Encoding: base64\r\n\r\naGk=\r\n").decoded().unwrap(), b"hi");
    assert_eq!(entity(b"Content-Transfer-Encoding: quoted-printable\r\n\r\na=20=\r\nb=C3=BC  \r\nend").decoded().unwrap(), "a bü\r\nend".as_bytes());
    assert_eq!(entity(b"\r\nas it is").decoded().unwrap(), b"as it is");
    assert!(entity(b"Content-Transfer-Encoding: base64\r\n\r\n***").decoded().is_err());
    assert!(entity(b"Content-Transfer-Encoding: quoted-printable\r\n\r\n=G1").decoded().is_err());
    assert!(entity(b"Content-Transfer-Encoding: uuencode\r\n\r\n").decoded().is_err());
}

#[test]
fn the_caps_hold() {
    let small = Limits { head: 100, head_fields: 3, mime_parts: 2, message: 10_000, ..limits() };
    assert!(matches!(Entity::parse(&[b"A: ".as_slice(), &[b'x'; 200], b"\r\n\r\n"].concat(), &small), Err(Error::TooLarge { what: "head", .. })));
    assert!(Entity::parse(b"A:\r\nA:\r\nA:\r\nA:\r\n\r\n", &small).is_ok());
    assert!(matches!(Entity::parse(b"A:\r\nA:\r\nA:\r\nA:\r\nA:\r\n\r\n", &small), Err(Error::TooLarge { what: "head-fields", .. })));
    assert_eq!(split(b"--b\r\n1\r\n--b\r\n2\r\n--b--", "b", &small).unwrap().len(), 2);
    assert!(matches!(split(b"--b\r\n1\r\n--b\r\n2\r\n--b\r\n3", "b", &small), Err(Error::TooLarge { what: "mime-parts", .. })));
    assert!(matches!(Entity::parse(&vec![b'x'; 10_001], &small), Err(Error::TooLarge { .. })));
}
