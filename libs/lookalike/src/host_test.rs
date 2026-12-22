use super::*;

#[test]
fn the_registered_domain_is_a_piece_of_the_name() {
    assert_eq!(registered("www.Example.co.uk"), Some("Example.co.uk"));
    assert_eq!(registered("example.com."), Some("example.com"));
    assert_eq!(registered(" a.b.example.de "), Some("example.de"));
    assert_eq!(registered("shop.pages.dev"), Some("shop.pages.dev"));
    assert_eq!(registered("a.shop.pages.dev"), Some("shop.pages.dev"));
    assert_eq!(registered("pages.dev"), None, "a suffix is nobody's");
    assert_eq!(registered("co.uk"), None);
    assert_eq!(
        registered("www。example。com"),
        Some("example。com"),
        "the dots a browser takes"
    );
}

#[test]
fn what_is_no_domain_is_none() {
    for name in [
        "",
        ".",
        "..",
        "localhost",
        "192.0.2.1",
        "2001:db8::1",
        "[2001:db8::1]",
        "example.com:443",
        "a b.com",
        "a@example.com",
        "https://example.com",
        ".example.com",
        "a..b",
    ] {
        assert_eq!(Host::parse(name), None, "{name:?}");
        assert_eq!(registered(name), None, "{name:?}");
    }
    assert_eq!(
        Host::parse(&format!("{}.com", "a".repeat(64))),
        None,
        "a label of 64 letters"
    );
    assert_eq!(Host::parse(&"a.".repeat(200)), None);
    assert_eq!(Host::parse(&"\u{1F600}".repeat(5000)), None);
    // any two characters, wherever they stand
    for c in (0..=0x2FFu32)
        .chain(0x2000..=0x206F)
        .filter_map(char::from_u32)
    {
        let _ = registered(&format!("{c}{c}.{c}m"));
        let _ = readable(&format!("a{c}.{c}om"));
    }
}

#[test]
fn a_foreign_letter_is_shown_twice() {
    assert_eq!(readable("WWW.Example.COM"), "www.example.com");
    assert_eq!(
        readable("xn--pypal-4ve.example"),
        "pаypal.example (xn--pypal-4ve.example)"
    );
    assert_eq!(
        readable("pаypal.example"),
        "pаypal.example (xn--pypal-4ve.example)"
    );
    assert_eq!(readable("not a host\u{202E}\n"), "not a host");
}

#[test]
fn invisible_letters_are_gone() {
    for name in [
        "pay\u{200B}pal.com",
        "pay\u{3164}pal.com",
        "xn--paypal-gf0c.com",
        "xn--paypal-.com",
        "xn--paypal-dja.com",
    ] {
        let host = Host::parse(name).unwrap();
        assert!(
            host.odd,
            "{name}: written like paypal.com, and another name"
        );
        assert!(!host.is_below("paypal.com"));
        assert!(readable(name).contains("xn--"), "{}", readable(name));
    }
    let below = Host::parse("a\u{200B}b.example.com").unwrap();
    assert!(
        !below.odd && below.is_below("example.com"),
        "what stands below a name is its owner's"
    );
    assert_eq!(Host::parse("\u{200B}.com"), None);
}

#[test]
fn letters_a_browser_turns_into_plain_ones_are_plain_here() {
    for name in [
        "ｐａｙｐａｌ．ｃｏｍ",
        "ⓟⓐⓨⓟⓐⓛ.com",
        "paypaⅼ.com",
        "PAYPAL。COM",
    ] {
        let host = Host::parse(name).unwrap();
        assert_eq!(
            (host.text().as_str(), host.odd),
            ("paypal.com", false),
            "{name}"
        );
    }
    // a browser keeps the sharp s: another domain than the one with ss
    for name in ["strauß.example", "STRAUẞ.example", "xn--strau-pqa.example"] {
        let host = Host::parse(name).unwrap();
        assert_eq!(
            (host.text().as_str(), host.odd),
            ("strauß.example", false),
            "{name}"
        );
        assert_eq!(readable(name), "strauß.example (xn--strau-pqa.example)");
    }
    // the same inside an xn-- label is no honest name
    assert!(
        Host::parse("xn--facebook-4xf.com").is_some_and(|h| h.odd || h.text() != "facebook.com")
    );
}
