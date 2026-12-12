use super::*;

const KEY: &str = "9f2c0000000000000000000000000000000000000000000000000000000000ab";

fn key() -> [u8; 32] {
    unhex::<32>(KEY).unwrap()
}

#[test]
fn a_link_has_an_origin_an_id_and_a_publisher_key() {
    let (link, publisher) = parse_pinned(&format!("https://drive.azlin.io/l/abcdefghijkl#pk={KEY}")).unwrap();
    assert_eq!(link, PublicLink { origin: "https://drive.azlin.io".to_string(), id: "abcdefghijkl".to_string() });
    assert_eq!(publisher, key());
    assert_eq!(link.endpoint(), "https://drive.azlin.io/l/abcdefghijkl");
    assert_eq!(link.host(), "drive.azlin.io");
}

#[test]
fn the_host_and_the_key_are_taken_in_lower_case_and_the_rest_of_the_fragment_is_never_kept() {
    let (link, publisher) = parse_pinned(&format!("  HTTPS://Drive.Azlin.IO:8443/l/pages-of-mine#share=abc&pk={}  ", KEY.to_uppercase())).unwrap();
    assert_eq!(link.origin, "https://drive.azlin.io:8443");
    assert_eq!(link.id, "pages-of-mine");
    assert_eq!(publisher, key());
    assert!(!link.endpoint().contains("share"));
}

#[test]
fn plain_http_is_for_this_computer_only() {
    for host in ["127.0.0.1:8080", "localhost:9", "[::1]:8080", "[::1]"] {
        let (link, _) = parse_pinned(&format!("http://{host}/l/abcdefghijkl#pk={KEY}")).unwrap();
        assert!(link.origin.starts_with("http://"), "{host}");
    }
    for host in ["example.org", "10.0.0.1", "127.0.0.2", "localhost.example.org"] {
        let error = parse_pinned(&format!("http://{host}/l/abcdefghijkl#pk={KEY}")).unwrap_err();
        assert!(error.contains("plain http"), "{host}: {error}");
    }
}

#[test]
fn a_link_with_no_publisher_key_is_refused() {
    for text in ["https://drive.azlin.io/l/abcdefghijkl", "https://drive.azlin.io/l/abcdefghijkl#", "https://drive.azlin.io/l/abcdefghijkl#share=abc"] {
        let error = parse_pinned(text).unwrap_err();
        assert!(error.contains("no publisher key"), "{text}: {error}");
        assert!(parse(text).is_ok(), "{text}: without the pin the link itself is readable");
    }
}

#[test]
fn a_publisher_key_that_is_no_key_is_refused() {
    for pk in ["", "abc", &KEY[..62], &format!("{KEY}00"), &KEY.replace('9', "z")] {
        let error = parse(&format!("https://drive.azlin.io/l/abcdefghijkl#pk={pk}")).unwrap_err();
        assert!(error.contains("64 hexadecimal digits"), "{pk}: {error}");
    }
    let error = parse(&format!("https://drive.azlin.io/l/abcdefghijkl#pk={KEY}&pk={KEY}")).unwrap_err();
    assert!(error.contains("two pk"), "{error}");
}

#[test]
fn the_path_is_l_and_an_id_or_a_slug() {
    for id in ["abcdefghijkl", "abcdefg23456", "my-pages", "a2b", "site-2026-final", "with0digits1", "abcdefghijk1"] {
        parse(&format!("https://drive.azlin.io/l/{id}#pk={KEY}")).unwrap_or_else(|error| panic!("{id}: {error}"));
    }
    for id in ["", "ab", "ABCDEFGHIJKL", "-ab", "ab-", "a--b", "has space", "a/b", "ä", &"a".repeat(65), "abcdefghijkl/"] {
        assert!(parse(&format!("https://drive.azlin.io/l/{id}#pk={KEY}")).is_err(), "{id}");
    }
    for path in ["", "/", "/x/abcdefghijkl", "/l", "/l/", "/L/abcdefghijkl"] {
        assert!(parse(&format!("https://drive.azlin.io{path}#pk={KEY}")).is_err(), "{path}");
    }
}

#[test]
fn what_is_not_a_plain_link_is_refused() {
    let id = "abcdefghijkl";
    for text in [
        format!("ftp://drive.azlin.io/l/{id}#pk={KEY}"),
        format!("drive.azlin.io/l/{id}#pk={KEY}"),
        format!("https://user@drive.azlin.io/l/{id}#pk={KEY}"),
        format!("https://drive.azlin.io/l/{id}?x=1#pk={KEY}"),
        format!("https://drive.azlin.io:0/l/{id}#pk={KEY}"),
        format!("https://drive.azlin.io:99999/l/{id}#pk={KEY}"),
        format!("https://drive.azlin.io:/l/{id}#pk={KEY}"),
        format!("https://drive..azlin.io/l/{id}#pk={KEY}"),
        format!("https://-drive.azlin.io/l/{id}#pk={KEY}"),
        format!("https:///l/{id}#pk={KEY}"),
        format!("https://drive.azlin.io/l/{id} #pk={KEY}"),
        format!("https://drive.azlin.io/l/{id}\n#pk={KEY}"),
        format!("https://[::2]:8080/l/{id}#pk={KEY}"),
        format!("https://{}/l/{id}#pk={KEY}", "a".repeat(HOST_MAX + 1)),
        format!("https://drive.azlin.io/l/{id}#pk={KEY}{}", "&x=1".repeat(LINK_MAX)),
    ] {
        assert!(parse(&text).is_err(), "{:?}", &text[..text.len().min(80)]);
    }
}

#[test]
fn the_address_of_a_place_file_has_no_fragment() {
    let link = PublicLink::parse_endpoint("https://drive.azlin.io/l/abcdefghijkl").unwrap();
    assert_eq!(link.endpoint(), "https://drive.azlin.io/l/abcdefghijkl");
    assert!(PublicLink::parse_endpoint(&format!("https://drive.azlin.io/l/abcdefghijkl#pk={KEY}")).is_err());
}
