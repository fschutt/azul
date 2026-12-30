use super::*;

fn said(uid: u32, groups: &[&str]) -> Said {
    Said { uid, gid: 471, groups: groups.iter().map(|name| name.to_string()).collect() }
}

#[test]
fn an_account_that_is_the_person_or_opens_too_much_is_refused() {
    assert_eq!(judge(&said(471, &["_azcijob", "everyone"]), 501), Ok(()));
    // the end of all programs of such a user would end those of the person, or all
    assert_eq!(judge(&said(501, &["_azcijob"]), 501), Err(Lack::SameUser { uid: 501 }));
    assert_eq!(judge(&said(0, &["wheel"]), 501), Err(Lack::SameUser { uid: 0 }));
    for group in CLOSED_GROUPS {
        assert_eq!(judge(&said(471, &["_azcijob", group]), 501), Err(Lack::Group(group.to_string())));
    }
}

#[test]
fn the_folder_of_the_jobs_is_as_it_was_made() {
    assert_eq!(judge_place(501, 471, 0o040710, 501, 471), Ok(()));
    assert_eq!(judge_place(471, 471, 0o040710, 501, 471), Err(PlaceIs::OfAnother));
    assert_eq!(judge_place(501, 20, 0o040710, 501, 471), Err(PlaceIs::OtherGroup));
    for mode in [0o711, 0o770, 0o750, 0o1710, 0o777] {
        assert_eq!(judge_place(501, 471, 0o040000 | mode, 501, 471), Err(PlaceIs::TooOpen { mode }));
    }
}

#[test]
fn the_lines_open_one_account_for_one_user() {
    let lines = setup_lines("alice", 471);
    assert!(lines.starts_with("OWNER=alice NUMBER=471\n"), "{lines}");
    assert!(lines.contains(": \"${OWNER:?}\" && echo \"$OWNER ALL=(_azcijob) NOPASSWD: ALL\"") && lines.contains("-o \"${OWNER:?}\" -g _azcijob -m 0710 /private/var/azci-job"), "{lines}");
    assert!(!lines.contains("ALL=(ALL)"));
    assert_eq!(lines.matches("\"${NUMBER:?}\"").count(), 3);
    assert_eq!(free_number(&|number| number < 453), Some(453));
    assert_eq!(free_number(&|_| true), None);
}

#[test]
fn a_name_that_sudo_reads_as_more_than_one_user_is_refused() {
    for name in ["alice", "a.b-c_1", "Alice"] {
        assert!(fits_sudo(name), "{name}");
    }
    for name in ["", "ALL", "ADMINS_2", "-alice", "%staff", "alice bob", "alice,bob", "a;b", "a$b"] {
        assert!(!fits_sudo(name), "{name}");
    }
}

#[test]
fn no_other_system_has_the_account() {
    if !cfg!(target_os = "macos") {
        assert_eq!(look(501), Err(Lack::System));
    }
    assert_eq!(as_job_user().len(), 5);
}

#[test]
fn only_the_two_folders_of_the_system_are_temporary() {
    for path in ["/private/var/folders/zz/abc/T", "/private/var/folders/zz/abc/C"] {
        assert!(is_temporary(Path::new(path)), "{path}");
    }
    for path in ["/", "/private/var/folders", "/private/var/folders/zz/abc", "/private/var/folders/zz/abc/0", "/private/var/folders/zz/../T", "/Users/x/T", "/private/var/folders/zz/abc/T/x", "/private/var/folders/T"] {
        assert!(!is_temporary(Path::new(path)), "{path}");
    }
}

#[test]
fn tools_from_elsewhere_are_not_opened() {
    let xcode = Tools::from(Some(Path::new("/Applications/Xcode_27.app/Contents/Developer")));
    assert_eq!(xcode.folder(), Path::new("/Applications/Xcode_27.app"));
    assert!(xcode.programs()[0].ends_with("XcodeDefault.xctoolchain/usr/bin"));
    for other in [None, Some("/Library/Developer/CommandLineTools"), Some("/Users/x/Xcode.app/Contents/Developer"), Some("/Applications/a/Xcode.app/Contents/Developer"), Some("/")] {
        let tools = Tools::from(other.map(Path::new));
        assert_eq!((tools.folder(), tools.programs()), (COMMAND_LINE.into(), vec!["/Library/Developer/CommandLineTools/usr/bin".into()]), "{other:?}");
    }
}
