use super::{Url, UrlError};

fn url(text: &str) -> Url {
    Url::parse(text).unwrap_or_else(|e| panic!("{text}: {e}"))
}

#[test]
fn an_address_is_read_with_its_host_port_and_path() {
    let u = url(" https://Dav.Example.org/remote.php/dav/ ");
    assert_eq!((u.host(), u.path()), ("dav.example.org", "/remote.php/dav/"));
    assert_eq!(u.to_string(), "https://dav.example.org/remote.php/dav/");
    assert_eq!(url("https://a.example").to_string(), "https://a.example/");
    assert_eq!(url("https://a.example:443/x").to_string(), "https://a.example/x");
    assert_eq!(url("https://a.example:8443/x").to_string(), "https://a.example:8443/x");
    assert_eq!(url("https://[2001:db8::1]:8443/x").to_string(), "https://[2001:db8::1]:8443/x");
}

#[test]
fn an_address_without_encryption_or_with_a_login_is_refused() {
    assert_eq!(Url::parse("http://dav.example.org/"), Err(UrlError::NotEncrypted));
    assert_eq!(Url::parse("http://192.168.1.4/"), Err(UrlError::NotEncrypted));
    assert_eq!(Url::parse("https://ann:secret@dav.example.org/"), Err(UrlError::HasLogin));
    assert_eq!(Url::parse("file:///etc/passwd"), Err(UrlError::Scheme("file".into())));
    for bad in ["", "dav.example.org", "https://", "https://a b/", "https://a\n.example/", "https://a.example:0/", "https://a..b/"] {
        assert_eq!(Url::parse(bad), Err(UrlError::NotAnAddress), "{bad:?}");
    }
}

#[test]
fn a_servers_href_is_read_at_the_address_of_the_request() {
    let at = url("https://dav.example.org/dav/ann/contacts/");
    let joined = |href: &str| at.join(href).unwrap().to_string();
    assert_eq!(joined("/dav/ann/"), "https://dav.example.org/dav/ann/");
    assert_eq!(joined("a.vcf"), "https://dav.example.org/dav/ann/contacts/a.vcf");
    assert_eq!(joined("../calendars/"), "https://dav.example.org/dav/ann/calendars/");
    assert_eq!(joined("../../../../../x"), "https://dav.example.org/x");
    // iCloud's home sets are on another host, with the port written out
    assert_eq!(joined("https://p42-caldav.icloud.com:443/1/calendars/"), "https://p42-caldav.icloud.com/1/calendars/");
    assert_eq!(at.join("http://dav.example.org/x"), Err(UrlError::NotEncrypted));
    // sloppy servers do not encode
    assert_eq!(joined("/dav/ann/Ben Müller.vcf"), "https://dav.example.org/dav/ann/Ben%20M%C3%BCller.vcf");
    // a colon in a name is no scheme
    assert_eq!(joined("/dav/urn:uuid:1.ics"), "https://dav.example.org/dav/urn:uuid:1.ics");
}

#[test]
fn two_spellings_of_one_address_compare_equal() {
    let key = |text: &str| url(text).key();
    assert_eq!(key("https://a.example/x%2dy/"), key("https://a.example/x-y"));
    assert_eq!(key("https://a.example/ann%40example.org/a.vcf"), key("https://a.example/ann@example.org/a.vcf"));
    assert_ne!(key("https://a.example/a%2Fb"), key("https://a.example/a/b"), "an encoded slash is part of a name");
    assert_ne!(key("https://a.example/A"), key("https://a.example/a"));
}

#[test]
fn a_collection_holds_only_what_is_directly_in_it() {
    let book = url("https://dav.example.org/dav/ann%40example.org/contacts/");
    let holds = |href: &str| book.holds(&book.join(href).unwrap());
    assert!(holds("a.vcf"));
    assert!(holds("/dav/ann@example.org/contacts/a.vcf"));
    assert!(!holds("/dav/ann@example.org/contacts/"), "itself");
    assert!(!holds("sub/a.vcf"));
    assert!(!holds("sub/"));
    assert!(!holds("/dav/ben@example.org/contacts/a.vcf"));
    assert!(!holds("/dav/ann@example.org/contacts2/a.vcf"));
    assert!(!holds("https://evil.example/dav/ann@example.org/contacts/a.vcf"));
}

#[test]
fn an_entry_keeps_its_name_in_a_collection_that_moved() {
    let (old, new) = (url("https://p1.example.org/a/book/"), url("https://p2.example.org/b/book"));
    let entry = old.join("J%C3%BC%20rgen.vcf").unwrap();
    assert_eq!(new.same_entry(&entry).to_string(), "https://p2.example.org/b/book/J%C3%BC%20rgen.vcf");
    assert_eq!(old.same_entry(&new.same_entry(&entry)), entry);
}

#[test]
fn a_new_entrys_name_is_encoded() {
    let book = url("https://dav.example.org/book");
    assert_eq!(book.entry("a b/ü.vcf").to_string(), "https://dav.example.org/book/a%20b%2F%C3%BC.vcf");
    assert!(book.as_folder().holds(&book.entry("a b/ü.vcf")));
}
