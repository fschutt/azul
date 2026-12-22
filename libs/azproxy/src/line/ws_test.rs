use super::*;

const MASK: [u8; 4] = [0x37, 0xfa, 0x21, 0x3d];

/// A frame as a client sends it. Written out here on its own, not with the code under test.
fn client(first: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![first];
    match payload.len() {
        len @ 0..=125 => out.push(0x80 | len as u8),
        len @ 126..=65_535 => out.extend_from_slice(&[0x80 | 126, (len >> 8) as u8, len as u8]),
        len => {
            out.push(0x80 | 127);
            out.extend_from_slice(&(len as u64).to_be_bytes());
        }
    }
    out.extend_from_slice(&MASK);
    out.extend(payload.iter().enumerate().map(|(at, byte)| byte ^ MASK[at % 4]));
    out
}

fn all(bytes: &[u8]) -> Result<Vec<Event>, Fault> {
    let mut reader = Reader::new(1000);
    reader.push(bytes);
    let mut out = Vec::new();
    while let Some(event) = reader.next()? {
        out.push(event);
    }
    Ok(out)
}

#[test]
fn the_accept_value_is_the_one_of_the_rfc() {
    // RFC 6455, 1.3.
    assert_eq!(accept_key("dGhlIHNhbXBsZSBub25jZQ==").unwrap(), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    for bad in ["", "dGhlIHNhbXBsZSBub25jZQ", "dGhlIHNhbXBsZSBub25jZQ=", "dGhlIHNhbXBsZSBub25jZQQQ", "dGhlIHNhbXBsZSBub25j\r\n==", "dGhlIHNhbXBsZSBub25jZQ==AAAA"] {
        assert_eq!(accept_key(bad), None, "{bad:?}");
    }
}

#[test]
fn the_examples_of_the_rfc_are_read() {
    // RFC 6455, 5.7: a masked "Hello" as text, which the line does not take; the same bytes as a binary message; a masked pong.
    let text = [0x81, 0x85, 0x37, 0xfa, 0x21, 0x3d, 0x7f, 0x9f, 0x4d, 0x51, 0x58];
    assert_eq!(all(&text).unwrap_err().code, 1003);
    let mut binary = text;
    binary[0] = 0x82;
    assert_eq!(all(&binary).unwrap(), [Event::Message(b"Hello".to_vec())]);
    let pong = [0x8a, 0x85, 0x37, 0xfa, 0x21, 0x3d, 0x7f, 0x9f, 0x4d, 0x51, 0x58];
    assert_eq!(all(&pong).unwrap(), [Event::Pong]);
}

#[test]
fn the_heads_of_the_server_are_the_ones_of_the_rfc() {
    // RFC 6455, 5.7: an unmasked ping "Hello", 256 bytes and 64 KiB of binary data.
    let head = |kind, len| {
        let mut out = Vec::new();
        write_head(&mut out, kind, len);
        out
    };
    assert_eq!(head(PING, 5), [0x89, 0x05]);
    assert_eq!(head(BINARY, 125), [0x82, 125]);
    assert_eq!(head(BINARY, 126), [0x82, 126, 0, 126]);
    assert_eq!(head(BINARY, 256), [0x82, 0x7E, 0x01, 0x00]);
    assert_eq!(head(BINARY, 65_536), [0x82, 0x7F, 0, 0, 0, 0, 0, 1, 0, 0]);
}

#[test]
fn a_message_in_parts_is_one_message_and_a_ping_may_stand_between_them() {
    let bytes = [client(0x02, b"Hel"), client(0x89, b"now"), client(0x00, b""), client(0x80, b"lo")].concat();
    assert_eq!(all(&bytes).unwrap(), [Event::Ping(b"now".to_vec()), Event::Message(b"Hello".to_vec())]);
    // The same bytes one by one.
    let (mut reader, mut events) = (Reader::new(1000), Vec::new());
    for byte in &bytes {
        reader.push(&[*byte]);
        while let Some(event) = reader.next().unwrap() {
            events.push(event);
        }
    }
    assert_eq!(events, [Event::Ping(b"now".to_vec()), Event::Message(b"Hello".to_vec())]);
    assert!(!reader.is_inside());
}

#[test]
fn what_is_not_the_protocol_ends_the_connection() {
    let mut open = client(0x82, b"Hello");
    open[1] &= 0x7F;
    let long = |bytes: &[u8]| [bytes, &MASK, &[0; 200]].concat();
    let cases: [(&str, Vec<u8>, u16); 13] = [
        ("no mask", open, 1002),
        ("a reserved bit", client(0xC2, b"x"), 1002),
        ("a kind nobody knows", client(0x83, b"x"), 1002),
        ("a control kind nobody knows", client(0x8B, b"x"), 1002),
        ("a part of nothing", client(0x80, b"x"), 1002),
        ("a message inside a message", [client(0x02, b"a"), client(0x82, b"b")].concat(), 1002),
        ("a ping in parts", client(0x09, b"x"), 1002),
        ("a long ping", client(0x89, &[0; 126]), 1002),
        ("half a code", client(0x88, b"x"), 1002),
        ("5 written with two bytes", long(&[0x82, 0xFE, 0, 5]), 1002),
        ("200 written with eight bytes", long(&[0x82, 0xFF, 0, 0, 0, 0, 0, 0, 0, 200]), 1002),
        ("the top bit of the length", long(&[0x82, 0xFF, 0x80, 0, 0, 0, 0, 0, 0, 0]), 1002),
        ("a message over the cap", client(0x82, &[0; 1001]), 1009),
    ];
    for (what, bytes, code) in cases {
        assert_eq!(all(&bytes).map_err(|fault| fault.code), Err(code), "{what}");
    }
}

#[test]
fn a_length_over_the_cap_is_refused_before_its_bytes_come() {
    // The word of the client alone: 4 GiB, and parts that add up.
    let mut reader = Reader::new(1000);
    reader.push(&[0x82, 0xFF, 0, 0, 0, 1, 0, 0, 0, 0]);
    assert_eq!(reader.next().unwrap_err().code, 1009);
    assert!(reader.held() < 1000);
    let mut reader = Reader::new(1000);
    reader.push(&client(0x02, &[1; 600]));
    assert_eq!(reader.next(), Ok(None));
    reader.push(&client(0x80, &[1; 401])[..8]);
    assert_eq!(reader.next().unwrap_err().code, 1009);
}

#[test]
fn a_message_of_endless_empty_parts_ends() {
    let mut reader = Reader::new(1000);
    reader.push(&client(0x02, b"a"));
    let mut seen = 0;
    let fault = loop {
        match reader.next() {
            Ok(None) => reader.push(&client(0x00, b"")),
            Ok(Some(event)) => panic!("{event:?}"),
            Err(fault) => break fault,
        }
        seen += 1;
        assert!(seen < 1000);
    };
    assert_eq!(fault.code, 1008);
}

#[test]
fn a_reader_with_nothing_to_do_holds_no_memory() {
    let mut reader = Reader::new(65_541);
    reader.push(&client(0x82, &[7; 65_541]));
    assert_eq!(reader.next().unwrap(), Some(Event::Message(vec![7; 65_541])));
    assert_eq!(reader.next().unwrap(), None);
    assert_eq!((reader.held(), reader.is_inside()), (0, false));
}

#[test]
fn a_close_says_its_code_and_a_long_reason_is_cut_between_letters() {
    assert_eq!(all(&client(0x88, &[0x03, 0xE8])).unwrap(), [Event::Close(Some(1000))]);
    assert_eq!(all(&client(0x88, b"")).unwrap(), [Event::Close(None)]);
    let mut out = Vec::new();
    write_close(&mut out, 4401, "AZ_TOKEN");
    assert_eq!(out, [&[0x88, 10, 0x11, 0x31][..], b"AZ_TOKEN"].concat());
    let mut out = Vec::new();
    write_close(&mut out, 1000, &"ä".repeat(100));
    assert_eq!(usize::from(out[1]) + 2, out.len());
    assert!(out[1] <= 125 && std::str::from_utf8(&out[4..]).is_ok());
}

fn headers(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(name, value)| ((*name).to_string(), (*value).to_string())).collect()
}

#[test]
fn an_upgrade_needs_its_headers_once_and_has_no_body() {
    let good = [("Upgrade", "WebSocket"), ("Connection", "keep-alive, Upgrade"), ("Sec-WebSocket-Version", "13"), ("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ==")];
    let more = |extra: &[(&str, &str)]| read_upgrade(&headers(&[&good[..], extra].concat()));
    assert_eq!(more(&[("Sec-WebSocket-Protocol", "azl.v1, azl.token.abc"), ("sec-websocket-protocol", "x")]).unwrap().protocols, ["azl.v1", "azl.token.abc", "x"]);
    assert!(more(&[("Content-Length", "0")]).is_ok());
    for bad in [&[("Content-Length", "5")][..], &[("Transfer-Encoding", "chunked")], &[("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ==")], &[("Sec-WebSocket-Version", "8")]] {
        assert!(more(bad).is_err(), "{bad:?}");
    }
    for without in 0..good.len() {
        let mut less = good.to_vec();
        less.remove(without);
        assert!(read_upgrade(&headers(&less)).is_err(), "{without}");
    }
}
