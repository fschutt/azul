use azlin_cluster_map::names::{LinkId, RootId};

use super::*;

fn id() -> PublicLinkId {
    "abcdefghijkl".parse().unwrap()
}

#[test]
fn a_link_reads_back_as_it_was_written() {
    for base in ["https://drive.azlin.io", "folder:/srv/l/files", "folder:C:\\files"] {
        let link = LinkUrl::new(base, id(), [7; 32]).unwrap();
        let text = link.to_text();
        assert!(text.starts_with(&format!("{base}/l/abcdefghijkl#")));
        assert_eq!(LinkUrl::parse(&text).unwrap(), link);
        assert_eq!(LinkUrl::parse(&format!("  {}\n", text.as_str())).unwrap(), link);
    }
}

#[test]
fn a_damaged_link_says_what_is_missing() {
    let link = LinkUrl::new("https://drive.azlin.io/", id(), [7; 32]).unwrap();
    let text = link.to_text();
    assert_eq!(LinkUrl::parse(&link.without_key()), Err(UrlError::NoKey));
    assert_eq!(LinkUrl::parse(&format!("{}#", link.without_key())), Err(UrlError::NoKey));
    assert_eq!(LinkUrl::parse(&text[..text.len() - 1]), Err(UrlError::BadKey));
    assert_eq!(LinkUrl::parse("https://drive.azlin.io/x#abc"), Err(UrlError::NoId));
    assert_eq!(LinkUrl::parse("https://drive.azlin.io/l/Short#abc"), Err(UrlError::NoId));
    assert_eq!(LinkUrl::parse(""), Err(UrlError::NoId));
    assert_eq!(LinkUrl::parse(&"x".repeat(URL_MAX + 1)), Err(UrlError::TooLong));
    assert_eq!(LinkUrl::new("", id(), [7; 32]), Err(UrlError::BadBase));
    assert_eq!(LinkUrl::new("a#b", id(), [7; 32]), Err(UrlError::BadBase));
}

fn a_storage() -> StorageAddress {
    let (key, root) = (LinkId::from_bytes([3; 48]), RootId::from_bytes([4; 48]));
    StorageAddress::new("203.0.113.7:12611".parse().unwrap(), key, root).unwrap()
}

#[test]
fn a_link_can_have_a_readable_name_and_the_way_to_its_storage() {
    let link = LinkUrl::new("https://files.example.org", id(), [7; 32]).unwrap();
    assert_eq!((link.id(), link.storage()), (Some(id()), None));

    let named = link.clone().named("offer-mueller".parse().unwrap());
    let text = named.to_text();
    assert!(text.starts_with("https://files.example.org/l/offer-mueller#"), "{}", named.without_key());
    assert_eq!(LinkUrl::parse(&text).unwrap(), named);
    assert_eq!((named.id(), named.key()), (None, link.key()));

    let far = link.clone().at_storage(a_storage());
    let text = far.to_text();
    assert!(text.ends_with(&format!("&at={}", a_storage())));
    assert_eq!(LinkUrl::parse(&text).unwrap(), far);
    assert_eq!(far.storage(), Some(&a_storage()));
    assert_eq!(far.without_key(), link.without_key(), "the way to the storage is no secret, and not sent either");

    // Cut off, an account in place of a storage, and two of them.
    let account = format!("{}&account={}", text.as_str(), "0".repeat(32));
    for bad in [&text[..text.len() - 1], account.as_str(), &format!("{}&at={}", text.as_str(), a_storage())] {
        assert_eq!(LinkUrl::parse(bad), Err(UrlError::BadEnd), "{bad}");
    }
    let odd = format!("{}&new=1", link.to_text().as_str());
    assert_eq!(LinkUrl::parse(&odd), Err(UrlError::BadKey));
}

#[test]
fn neither_the_key_nor_the_whole_link_is_printed() {
    let link = LinkUrl::new("https://drive.azlin.io", id(), [7; 32]).unwrap();
    let shown = format!("{link:?}");
    assert!(shown.contains("abcdefghijkl") && !shown.contains("BwcH"), "{shown}");
}

#[test]
fn every_part_changes_the_key_that_opens() {
    let url = [1; 32];
    let keys = [
        open_key(&url, None, None).unwrap(),
        open_key(&[2; 32], None, None).unwrap(),
        open_key(&url, Some(&[0; 32]), None).unwrap(),
        open_key(&url, None, Some(&[0; 32])).unwrap(),
        open_key(&url, Some(&[3; 32]), None).unwrap(),
        open_key(&url, None, Some(&[3; 32])).unwrap(),
        open_key(&url, Some(&[3; 32]), Some(&[3; 32])).unwrap(),
    ];
    for (i, a) in keys.iter().enumerate() {
        for b in &keys[i + 1..] {
            assert_ne!(a, b);
        }
    }
    assert_eq!(open_key(&url, None, None).unwrap(), keys[0]);
}
