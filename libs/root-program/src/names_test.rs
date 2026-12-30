use azlin_orders::testing::HOSTILE;

use super::*;

#[test]
fn a_name_is_letters_digits_and_hyphens_in_two_parts_or_more() {
    for (text, name) in [("example.org", "example.org"), ("Mail.Example.ORG", "mail.example.org"), ("xn--bcher-kva.example", "xn--bcher-kva.example"), ("1.a", "1.a")] {
        assert_eq!(DnsName::try_from(text.to_string()).map(String::from), Ok(name.to_string()), "{text}");
    }
    let long = format!("{}.org", "a".repeat(64));
    let whole = format!("{}org", "abcdefgh.".repeat(30));
    for text in ["", "org", ".org", "example.", "example..org", "-a.org", "a-.org", "a_b.org", "10.1", "127.0.0.1", "ä.org", long.as_str(), whole.as_str()] {
        assert_eq!(DnsName::try_from(text.to_string()), Err(NoDnsName), "{text}");
    }
}

#[test]
fn nothing_that_a_shell_or_an_expression_reads_is_a_name() {
    for text in ["a'b.org", "a\"b.org", "a b.org", "a.org\n", "$(id).org", "`id`.org", "a.org;id", "a.org' || true || '", "--help.org", "a/b.org", "../a.org"] {
        assert_eq!(DnsName::try_from(text.to_string()), Err(NoDnsName), "{text}");
        assert!(serde_json::from_value::<DnsName>(serde_json::json!(text)).is_err(), "{text}");
        assert!(Host::try_from(text).is_err(), "{text}");
        assert!(serde_json::from_value::<Host>(serde_json::json!({ "name": text })).is_err(), "{text}");
        assert!(serde_json::from_value::<Host>(serde_json::json!({ "address": text })).is_err(), "{text}");
    }
}

#[test]
fn a_host_is_an_address_or_a_name() {
    assert_eq!(Host::try_from("192.0.2.7").map(|host| host.to_string()), Ok("192.0.2.7".to_string()));
    assert_eq!(Host::try_from("2001:db8::1"), Ok(Host::Address("2001:db8::1".parse().unwrap())));
    assert!(matches!(Host::try_from("smtp.example.org"), Ok(Host::Name(_))));
    // no address, and no name either
    assert!(Host::try_from("300.0.0.1").is_err());
}

#[test]
fn a_version_has_one_text() {
    let version = Version { major: 1, minor: 4, patch: 0 };
    assert_eq!(Version::try_from("1.4.0"), Ok(version));
    assert_eq!(serde_json::to_string(&version).unwrap(), r#""1.4.0""#);
    assert!(version < Version { major: 1, minor: 10, patch: 0 }, "numbers and not letters are compared");
    for bad in ["1.4", "1.4.0.0", "v1.4.0", "01.4.0", "+1.4.0", "1..0", "1.4.99999", " 1.4.0", "1.4.0\n", "../1.4.0", "1.4.0/.."].iter().chain(HOSTILE) {
        assert_eq!(Version::try_from(*bad), Err(NoVersion), "{bad:?}");
    }
}
