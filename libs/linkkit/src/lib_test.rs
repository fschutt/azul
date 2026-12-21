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
    assert_eq!(LinkUrl::parse("https://drive.azlin.io/l/short#abc"), Err(UrlError::NoId));
    assert_eq!(LinkUrl::parse(""), Err(UrlError::NoId));
    assert_eq!(LinkUrl::parse(&"x".repeat(URL_MAX + 1)), Err(UrlError::TooLong));
    assert_eq!(LinkUrl::new("", id(), [7; 32]), Err(UrlError::BadBase));
    assert_eq!(LinkUrl::new("a#b", id(), [7; 32]), Err(UrlError::BadBase));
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
