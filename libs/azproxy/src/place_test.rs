use super::*;

fn link_place() -> Place {
    Place { source: Source::Link(PathBuf::from("/home/me/drive.json")), object: "pages/site.sdt".to_string(), publisher: Some([7; 32]) }
}

#[test]
fn a_place_round_trips_with_a_link_and_with_a_folder() {
    let place = link_place();
    assert_eq!(Place::parse(&place.to_text()).unwrap(), place);
    let folder = Place { source: Source::Folder(PathBuf::from("/srv/drive")), object: "site.sdt".to_string(), publisher: None };
    assert_eq!(Place::parse(&folder.to_text()).unwrap(), folder);
    assert_eq!(folder.to_text(), "azproxy-place 1\nfolder /srv/drive\nobject site.sdt\nfollow latest\n");
}

#[test]
fn the_text_names_the_rule_it_follows() {
    assert!(link_place().to_text().contains("\nfollow latest\n"));
}

#[test]
fn a_place_without_a_drive_a_relative_path_or_another_rule_is_refused() {
    assert_eq!(Place::parse("azproxy-place 1\nobject a.sdt\nfollow latest\n").unwrap_err().code, "place-source");
    assert_eq!(Place::parse("azproxy-place 1\nlink drive.json\nobject a.sdt\nfollow latest\n").unwrap_err().code, "place-source");
    let pinned = Place::parse("azproxy-place 1\nlink /d.json\nobject a.sdt\nfollow root\n").unwrap_err();
    assert_eq!(pinned.code, "place-follow");
    assert!(pinned.message.contains("latest"), "{}", pinned.message);
    assert_eq!(Place::parse("azproxy-place 1\nlink /d.json\nobject a.sdt\n").unwrap_err().code, "file-line");
}

#[test]
fn the_publisher_must_be_a_key() {
    let base = "azproxy-place 1\nlink /d.json\nobject a.sdt\nfollow latest\n";
    assert_eq!(Place::parse(&format!("{base}publisher abc\n")).unwrap_err().code, "place-publisher");
    assert_eq!(Place::parse(&format!("{base}publisher {}\n", "AB".repeat(32))).unwrap_err().code, "place-publisher");
    assert!(Place::parse(&format!("{base}publisher {}\n", "ab".repeat(32))).is_ok());
    assert!(Place::parse(&format!("{base}extra 1\n")).is_err());
}

#[test]
fn an_object_is_a_plain_relative_path() {
    for good in ["a.sdt", "pages/site.sdt", "a b/c d.sdt"] {
        assert!(check_object(good).is_ok(), "{good}");
    }
    for bad in ["", "/a.sdt", "a//b", "../a", "a/./b", "a/..", ".azlin/x", "a\u{7}b", &"x".repeat(OBJECT_MAX + 1)] {
        assert_eq!(check_object(bad).unwrap_err().code, "place-object", "{bad:?}");
    }
}
