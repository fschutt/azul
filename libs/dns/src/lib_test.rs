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
    }
}

#[test]
fn no_network_is_no_handle() {
    assert_eq!(Network::from_handle(0), None);
    assert_eq!(Network::from_handle(0x64_cafe_d00d), Some(Network(0x64_cafe_d00d)));
}

/// The one thing this crate is for: no address of a public service stands in it, and the library that has some is never
/// asked for them.
#[test]
fn no_public_service_is_named_in_this_crate() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut read = 0;
    for file in std::fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().path()) {
        if file.file_name().is_some_and(|name| name == "lib_test.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&file).unwrap();
        for word in ["1.1.1.1", "8.8.8.8", "9.9.9.9", "::public()", "Resolver::system()", "ResolverConfig::system()", "ResolverConfig::default()", "DEFAULT_DNS_SERVERS", "lookup_dns_records", "with_fallback"] {
            assert!(!text.contains(word), "{}: {word}", file.display());
        }
        read += 1;
    }
    assert!(read >= 5, "{read}");
}
