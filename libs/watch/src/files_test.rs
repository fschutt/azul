use super::*;
use crate::help::Folder;

fn look(place: &Place) -> Items {
    let (items, left) = super::look(place).both();
    assert!(left.is_empty(), "{left:?}");
    items
}

#[test]
fn a_key_line_is_an_item_and_a_comment_is_none() {
    let folder = Folder::new();
    let path = folder.write("authorized_keys", "# mine\n\nssh-ed25519 AAAA me\n");
    let place = Place { path: path.clone(), holds: Holds::Keys };
    let before = look(&place);
    assert_eq!(before.0.len(), 1);
    fs::write(&path, "# mine\nssh-ed25519 AAAA me\ncommand=\"x\" ssh-ed25519 BBBB other\n").unwrap();
    let now = look(&place);
    let new = now.against(&before);
    assert_eq!(new.len(), 1);
    assert!(!serde_json::to_string(&now).unwrap().contains("BBBB"), "the key itself is not kept");
}

#[test]
fn accounts_and_the_groups_with_rights_are_read() {
    let folder = Folder::new();
    let passwd = folder.write("passwd", "root:x:0:0:root:/root:/bin/bash\nbroken\nbad:x:nine:0::/:/bin/sh\n");
    let group = folder.write("group", "sudo:x:27:zoe,adam\nusers:x:100:adam\n");
    let accounts = look(&Place { path: passwd, holds: Holds::Accounts });
    assert_eq!(accounts.0.into_iter().collect::<Vec<_>>(), vec![(Item::new(Kind::User, "root"), Mark::Account { number: 0, group: 0, home: "/root".into(), shell: "/bin/bash".into() })]);
    let groups = look(&Place { path: group, holds: Holds::Groups });
    assert_eq!(groups.0.into_iter().collect::<Vec<_>>(), vec![(Item::new(Kind::Group, "sudo"), Mark::Members { names: vec!["adam".into(), "zoe".into()] })]);
}

#[test]
fn units_are_found_one_folder_down_and_timers_are_timers() {
    let folder = Folder::new();
    folder.write("units/a.service", "[Service]\n");
    folder.write("units/x.target.wants/b.timer", "[Timer]\n");
    folder.write("units/readme.txt", "no unit");
    let found = look(&Place { path: folder.0.join("units"), holds: Holds::Units });
    assert_eq!(found.0.keys().map(|item| item.kind).collect::<Vec<_>>(), vec![Kind::Service, Kind::Timer]);
}

#[test]
fn a_file_with_too_many_keys_says_that_some_were_left_out() {
    let folder = Folder::new();
    let whose = Whose::of(crate::help::owner_of(&folder.0));
    let most = PLACE.of(whose);
    let text: String = (0..most + 3).map(|number| format!("ssh-ed25519 KEY{number}\n")).collect();
    let place = Place { path: folder.write("authorized_keys", text), holds: Holds::Keys };
    let (items, left) = super::look(&place).both();
    assert_eq!((items.0.len(), left), (most, crate::share::Left::from([(whose, 3)])));
    assert!(items.0.keys().all(|item| place.is_of_here(item)));
    assert!(!place.is_of_here(&Item::new(Kind::Port, "tcp 0.0.0.0:22")));
}

#[test]
fn a_file_that_is_too_long_is_one_item_that_changes_and_says_that_its_lines_are_missing() {
    let folder = Folder::new();
    let mut text = vec![b'#'; usize::try_from(MOST_FILE).unwrap()];
    let place = Place { path: folder.write("authorized_keys", &text), holds: Holds::Keys };
    assert_eq!(look(&place), Items::default(), "one long comment, and all of it was read");
    text.extend(b"\nssh-ed25519 EVIL x\n");
    folder.write("authorized_keys", &text);
    let (items, left) = super::look(&place).both();
    assert!(matches!(items.0.values().collect::<Vec<_>>()[..], [Mark::Closed { size, .. }] if *size == text.len() as u64), "{items:?}");
    assert_eq!(left, crate::share::Left::from([(Whose::of(crate::help::owner_of(&folder.0)), 1)]));
}

#[test]
fn a_place_that_is_not_there_has_no_items() {
    let folder = Folder::new();
    for holds in [Holds::Files(Kind::Login), Holds::Units, Holds::Keys, Holds::Accounts, Holds::Groups] {
        assert_eq!(look(&Place { path: folder.0.join("nothing"), holds }), Items::default());
    }
    assert_eq!(stamp(&folder.0.join("nothing")), None);
}

#[test]
fn the_stamp_of_a_folder_changes_with_what_is_read_in_it_and_with_no_other_file() {
    let folder = Folder::new();
    let place = Place { path: folder.0.join("units"), holds: Holds::Units };
    assert_eq!(place_stamp(&place), None);
    folder.write("units/x.target.wants/deep/c.service", "one");
    folder.write("units/x.target.wants/b.timer", "one");
    folder.write("units/readme.txt", "one");
    let before = place_stamp(&place);
    folder.write("units/readme.txt", "longer");
    folder.write("units/x.target.wants/deep/c.service", "longer");
    assert_eq!(place_stamp(&place), before, "no unit, and one that is too deep to be read");
    folder.write("units/x.target.wants/b.timer", "longer");
    assert_ne!(place_stamp(&place), before);
}

#[test]
fn a_file_is_fresh_for_a_second_after_its_change() {
    let stamp = PlaceStamp { own: (1, 0, 11), latest: 5_000 * 1_000_000, below: 0 };
    assert_eq!([4_000, 5_000, 5_999, 6_000].map(|now| is_fresh(&stamp, now)), [true, true, true, false], "one from the future is fresh too");
}

#[cfg(unix)]
#[test]
fn a_link_is_a_link_but_a_program_is_what_runs() {
    let folder = Folder::new();
    let program = folder.write("azci-1", "one");
    let link = folder.0.join("azci");
    std::os::unix::fs::symlink(&program, &link).unwrap();
    assert_eq!(mark_of(&link, Kind::Program), mark_of(&program, Kind::Program));
    assert!(matches!(mark_of(&link, Kind::Service), Some(Mark::Link { .. })));
}

#[cfg(unix)]
#[test]
fn the_mode_of_a_file_counts() {
    let folder = Folder::new();
    let path = folder.write("x", "one");
    crate::help::set_mode(&path, 0o644);
    let before = mark_of(&path, Kind::Login);
    crate::help::set_mode(&path, 0o666);
    assert_ne!(before, mark_of(&path, Kind::Login));
}

#[test]
fn the_lines_of_a_unit_come_without_secrets_and_without_its_environment() {
    let folder = Folder::new();
    let path = folder.write("a.service", "[Service]\nEnvironment=TOKEN=abc1\nExecStart=/x --token abc2 --api-key=abc3 --port 80\nUser=web\n");
    let lines = unit_lines(&path).join("\n");
    for secret in ["abc1", "abc2", "abc3"] {
        assert!(!lines.contains(secret), "{lines}");
    }
    assert!(lines.contains("--port 80") && lines.contains("User=web"), "{lines}");
}
