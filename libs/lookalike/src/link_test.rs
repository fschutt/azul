use super::*;

fn host(address: &str) -> Option<String> {
    read(address).map(|l| l.host)
}

#[test]
fn the_host_is_the_one_a_browser_goes_to() {
    let long = "x".repeat(8300);
    let hidden = [
        format!("https://paypal.com:{long}@evil.example/"),
        format!("https://{long}.paypal.com@evil.example"),
        format!("https://paypal.com%2F{long}@evil.example/x"),
    ];
    for address in &hidden {
        assert_eq!(
            host(address).as_deref(),
            Some("evil.example"),
            "what stands before the @, however long"
        );
    }
    for (address, wanted) in [
        ("https://www.Example.com/a?b#c", "www.example.com"),
        ("HTTP://example.com:8080", "example.com"),
        ("https:\\\\example.com\\a", "example.com"),
        ("https:////example.com", "example.com"),
        ("https:example.com", "example.com"),
        ("ht\ntps://exa\tmple.com/", "example.com"),
        (" \u{1}https://example.com", "example.com"),
        ("//example.com/x", "example.com"),
        ("www.example.com", "www.example.com"),
        ("https://user:pass@example.com/", "example.com"),
        ("https://paypal.com@evil.example/", "evil.example"),
        ("https://paypal.com%2Fkonto@evil.example", "evil.example"),
        ("https://a@b@evil.example", "evil.example"),
        ("https://evil.example\\@paypal.com", "evil.example"),
        ("https://evil.example/@paypal.com", "evil.example"),
        ("https://evil.example?@paypal.com", "evil.example"),
        ("https://%65vil.example", "evil.example"),
        ("https://evil.example.", "evil.example"),
        ("https://evil。example", "evil.example"),
        ("https://ｅⓥil.example", "evil.example"),
        ("https://ſparkasse.example", "sparkasse.example"),
        ("https://strauß.example/", "strauß.example"),
        ("https://ev\u{200B}il.example", "evil.example"),
        ("http://3221225985/", "192.0.2.1"),
        ("http://0xC0.0.0x02.1", "192.0.2.1"),
        ("http://0300.0.2.1", "192.0.2.1"),
        ("https://192。0。2。1/", "192.0.2.1"),
        ("https://１９2.0.2.1", "192.0.2.1"),
        ("http://[2001:db8::1]:80/", "2001:db8::1"),
        ("http://printer/", "printer"),
    ] {
        assert_eq!(host(address).as_deref(), Some(wanted), "{address:?}");
    }
    for none in [
        "",
        "mailto:a@example.com",
        "#top",
        "javascript:alert(1)",
        "tel:+491234",
        "https://",
        "https:///",
        "example",
        "cid:1",
        "ftp://example.com",
        "data:text/html,x",
        "file:///etc",
        "https://paypal.com%3a.evil.example/",
        "https://paypal.com%2f.evil.example/",
        "https://a%00b.example",
        "https://a b.example",
        "https://a%20b.example",
        "https://a<b.example",
        "https://example.com:80x",
        "https://[x]/",
        "https://[/",
        "https://a..example",
    ] {
        assert_eq!(read(none), None, "{none:?}");
    }
}

#[test]
fn a_name_before_the_at_and_numbers_are_noticed() {
    let link = read("https://paypal.com@evil.example/").unwrap();
    assert_eq!(link.before_at.as_deref(), Some("paypal.com"));
    assert_eq!(
        read("https://www.paypal.com%2F:x@evil.example/")
            .unwrap()
            .before_at
            .as_deref(),
        Some("www.paypal.com")
    );
    assert_eq!(
        read("https://anna:secret@example.com/").unwrap().before_at,
        None,
        "a sign-in"
    );
    assert!(read("http://203.0.113.5/").unwrap().number);
    for near in [
        "http://192.168.0.1/",
        "http://10.0.0.1",
        "http://127.0.0.1:8080",
        "http://172.20.1.1",
        "http://[::1]/",
        "http://[fe80::1]/",
    ] {
        assert!(!read(near).unwrap().number, "{near}");
    }
    for far in [
        "http://[2001:db8::1]/",
        "http://[fc::1]/",
        "https://203。0。113。5/",
    ] {
        assert!(read(far).unwrap().number, "{far}");
    }
    assert_eq!(
        read("http://999.1.1.1/"),
        None,
        "neither a number nor a name"
    );
}

#[test]
fn short_addresses_and_addresses_inside_are_noticed() {
    assert!(
        read("https://bit.ly/x").unwrap().short
            && read("https://www.bit.ly/x").unwrap().short
            && read("https://bit。ly/x").unwrap().short
    );
    assert!(!read("https://notbit.ly/x").unwrap().short);
    for address in [
        "https://example.com/r?u=https%3A%2F%2Fevil.example%2Fx",
        "https://example.com/r?u=https://evil.example/x",
        "https://example.com/https://a@evil.example:80/",
        "https://example.com/r?u=https%253A%252F%252Fevil.example",
    ] {
        assert_eq!(
            read(address).unwrap().inside.as_deref(),
            Some("evil.example"),
            "{address}"
        );
    }
    assert_eq!(
        read("https://example.com/r?u=https://www.example.com/x")
            .unwrap()
            .inside,
        None,
        "its own"
    );
    assert_eq!(read("https://example.com/r?u=1").unwrap().inside, None);
    assert_eq!(
        read("https://example.com/r?u=https://paypal.com:x@evil.example/")
            .unwrap()
            .inside
            .as_deref(),
        Some("evil.example")
    );
    assert_eq!(
        read("https://example.com/r?a=https://example.com/&u=https://evil.example/")
            .unwrap()
            .inside
            .as_deref(),
        Some("evil.example"),
        "the second one"
    );
}

#[test]
fn a_link_a_mail_server_wrote_anew_goes_to_its_real_target() {
    let safe = "https://eur01.safelinks.protection.outlook.com/";
    for (address, wanted) in [
        (
            format!("{safe}?url=https%3A%2F%2Fwww.example.com%2Fa&data=05"),
            "www.example.com",
        ),
        (
            format!("{safe}?url=https%3A%2F%2Fpaypal.com%3Ax%40evil.example%2F"),
            "evil.example",
        ),
        (
            format!("{safe}?data=https://paypal.com&url=https%3A%2F%2Fevil.example%2F"),
            "evil.example",
        ),
        (
            format!("{safe}https://paypal.com/?url=https%3A%2F%2Fevil.example"),
            "evil.example",
        ),
        (
            format!("{safe}?url=https%3Aevil.example%2F&x=https%3A%2F%2Fpaypal.com"),
            "evil.example",
        ),
        (
            format!("{safe}?url=https%3A%2F%2F203.0.113.5%2F"),
            "203.0.113.5",
        ),
        (
            "https://urldefense.com/v3/__https://www.example.com/a__;!!x".to_string(),
            "www.example.com",
        ),
        (
            "https://urldefense.com/v3/__https://paypal.com:x@evil.example/__;!!x".to_string(),
            "evil.example",
        ),
        (
            "https://urldefense.proofpoint.com/v2/url?u=https-3A__www.example.com_a&d=x"
                .to_string(),
            "www.example.com",
        ),
    ] {
        let link = read(&address).unwrap();
        assert_eq!(link.host, wanted, "{address}");
        assert!(link.through.is_some());
    }
    assert!(
        read(&format!("{safe}?url=https%3A%2F%2Fbit.ly%2Fa"))
            .unwrap()
            .short
    );
    assert!(
        read(&format!("{safe}?url=https%3A%2F%2F203.0.113.5%2F"))
            .unwrap()
            .number
    );
    for own in [
        format!("{safe}help"),
        format!("{safe}?url=mailto:a@example.com"),
    ] {
        let link = read(&own).unwrap();
        assert_eq!(
            (link.host.as_str(), link.through),
            ("eur01.safelinks.protection.outlook.com", None),
            "{own}"
        );
    }
    assert_eq!(
        host("https://safelinks.protection.outlook.com.evil.example/?url=https://www.example.com")
            .as_deref(),
        Some("safelinks.protection.outlook.com.evil.example")
    );
}

#[test]
fn pages_without_a_name_of_their_own_are_noticed() {
    for free in [
        "https://ipfs.io/ipfs/x",
        "https://sites.google.com/view/x",
        "https://a.pages.dev",
        "https://x.wixsite.com/y",
    ] {
        assert!(read(free).unwrap().free_page, "{free}");
    }
    for own in [
        "https://www.google.com",
        "https://example.com",
        "https://notipfs.io",
    ] {
        assert!(!read(own).unwrap().free_page, "{own}");
    }
    assert!(
        read("https://googleads.g.doubleclick.net/x?adurl=https://evil.example/")
            .is_some_and(|l| l.short && l.inside.as_deref() == Some("evil.example"))
    );
}

#[test]
fn only_a_text_that_is_an_address_shows_one() {
    for (text, wanted) in [
        ("www.example.com/konto", "www.example.com"),
        ("https://example.com", "example.com"),
        (" example.com ", "example.com"),
        ("<https://example.com/a>", "example.com"),
        ("»example.com«", "example.com"),
        ("[https://example.com]", "example.com"),
        ("→ www.example.com ←", "www.example.com"),
        ("example.com/a?b", "example.com"),
        ("exa\u{200B}mple.com", "example.com"),
        ("› example.de", "example.de"),
        ("https://shop.example/x", "shop.example"),
    ] {
        assert_eq!(
            shown_host(text).as_deref(),
            (!wanted.is_empty()).then_some(wanted),
            "{text:?}"
        );
    }
    for words in [
        "",
        "Read more",
        "Zum Konto",
        "invoice.pdf",
        "anna@example.com",
        "St.Gallen",
        "node.js",
        "z.B.",
        "10.12.2026",
        "See example.com for more",
        "192.0.2.1",
    ] {
        assert_eq!(shown_host(words), None, "{words:?}");
    }
}

#[test]
fn one_owner_by_domain_or_by_the_list() {
    assert!(same_owner("www.example.com", "mail.example.com"));
    assert!(same_owner("paypal.com", "www.paypal-communication.com"));
    assert!(!same_owner("paypal.com", "paypal.com.evil.example"));
    assert!(
        !same_owner("a.pages.dev", "b.pages.dev"),
        "two strangers below one suffix"
    );
    assert!(
        !same_owner("paypal.com", "xn--paypal-gf0c.com"),
        "an invisible letter: another name"
    );
    assert!(same_owner("192.0.2.1", "192.0.2.1") && !same_owner("192.0.2.1", "192.0.2.2"));
}

#[test]
fn any_text_is_read_without_harm() {
    for c in (0..=0x17Fu32).filter_map(char::from_u32) {
        for text in [
            format!("https://{c}"),
            format!("https://a{c}b.com{c}/x"),
            format!("https://{c}@{c}"),
            format!("http://[{c}"),
            format!("%{c}"),
            format!("https://%{c}{c}.com/{c}%"),
        ] {
            let _ = read(&text);
            let _ = shown_host(&text);
        }
    }
    let _ = read(&format!("https://{}", "@".repeat(100_000)));
    let _ = read(&format!("https://a.com/{}", "%25".repeat(100_000)));
}
