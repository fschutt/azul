//! What is asked at all.

use super::*;

#[test]
fn only_names_that_dns_can_have_are_asked() {
    for name in ["k._domainkey.shop.example", "_dmarc.example.org", "xn--mller-kva.example"] {
        assert!(is_name(name), "{name}");
    }
    let long = format!("{}.example", "a".repeat(64));
    for name in ["", "localhost", "a b.example", "a..example", ".example", "example.", "shop.example\0", "m\u{fc}ller.example", &long, &"a.".repeat(200)] {
        assert!(!is_name(name), "{name:?}");
        assert_eq!(Dns::of_this_computer(None).txt(name), Err(NoAnswer), "{name:?}");
        assert_eq!(Dns::of_this_computer(None).mx(name), Err(NoAnswer), "{name:?}");
    }
}

#[test]
fn no_network_is_no_handle() {
    assert_eq!(Network::from_handle(0), None);
    assert_eq!(Network::from_handle(0x64_cafe_d00d), Some(Network(0x64_cafe_d00d)));
}
