use super::*;
use azlin_syscalls::profile_mac::{checked, open_as_a_whole};

fn reach(net: Net) -> Reach {
    Reach { job: "/private/j/job-1".into(), files: "/private/j/job-1/files".into(), home: "/private/j/job-1/home".into(), seen: "/private/j/job-1/seen".into(), tools: "/Library/Developer/CommandLineTools".into(), temporary: vec!["/private/var/folders/zz/x/T".into()], net }
}

/// The profile without its comments.
fn rules(net: Net) -> String {
    text(&reach(net)).lines().filter(|line| !line.starts_with(';')).collect::<Vec<_>>().join("\n")
}

#[test]
fn a_profile_is_whole_and_opens_nothing_without_a_name_but_these() {
    for net in [Net::Closed, Net::Door(8123)] {
        let text = text(&reach(net));
        assert!(text.starts_with("(version 3)\n(deny default)\n"));
        assert_eq!(checked(&text), Ok(()));
        assert_eq!(open_as_a_whole(&text), ["mach-bootstrap", "process-fork", "dynamic-code-generation"]);
        assert!(text.ends_with("(deny file-write-setugid)\n"));
    }
}

/// A person who tries the profile by hand on a Mac takes that file, so it has to be the text that a job gets.
#[test]
fn the_text_that_is_tried_is_the_one_of_a_job() {
    let written = include_str!("mac_profile_test.sb");
    assert!(written == text_of_a_job(), "write this into mac_profile_test.sb:\n{}", text_of_a_job());
}

#[test]
fn a_service_is_opened_only_with_the_message_that_showed_the_need() {
    assert!(SERVICES.iter().all(|(name, needed)| name.contains('.') && needed.contains("mach-lookup")));
    let rules = rules(Net::Door(1));
    assert_eq!(rules.matches("mach-lookup").count(), SERVICES.len());
    for word in ["mach-register", "kern.proc", "/private/etc/passwd", "/private/etc/master.passwd", "/cores", "com.apple.trustd", "/private/var/run"] {
        assert!(!rules.contains(word), "{word}");
    }
}

#[test]
fn the_network_is_one_port_or_nothing() {
    assert!(!rules(Net::Closed).contains("remote"));
    let door = rules(Net::Door(8123));
    assert_eq!(door.matches("remote").count(), 1);
    assert!(door.contains("(remote tcp \"localhost:8123\")"));
}

#[test]
fn a_folder_is_a_parameter_and_never_a_rule() {
    let odd = "/private/x\")(allow default)(\"";
    let words = words(&Reach { job: odd.into(), files: odd.into(), home: odd.into(), seen: odd.into(), tools: odd.into(), temporary: vec![odd.into()], net: Net::Closed });
    let text = words.last().and_then(|word| word.to_str()).unwrap();
    assert!(!text.contains("allow default"));
    for name in ["JOB", "FILES", "HOME", "SEEN", "TOOLS", "TEMPORARY0"] {
        assert!(words.contains(&OsString::from(format!("{name}={odd}"))) && text.contains(&format!("(param \"{name}\")")), "{name}");
    }
    assert_eq!(command(&words).unwrap().get_program(), std::ffi::OsStr::new(PROGRAM));
}

/// `chflags` and `chmod` go through the folder of a job that ran as the person.
#[test]
fn the_programs_that_open_the_folder_of_a_job_change_rights_there_and_no_more() {
    let odd = "/private/x\")(allow default)(\"";
    let words = cleaning(Path::new(odd));
    let text = words.last().and_then(|word| word.to_str()).unwrap();
    assert!(words.contains(&OsString::from(format!("JOB={odd}"))) && !text.contains("allow default"));
    assert_eq!(checked(text), Ok(()));
    assert_eq!(open_as_a_whole(text), ["mach-bootstrap"]);
    let own = CLEANING.lines().filter(|line| !line.starts_with(';'));
    let writes: Vec<&str> = own.clone().filter(|line| line.contains("file-write")).collect();
    assert_eq!(writes, [r#"(allow file-read* file-test-existence file-write-flags file-write-mode file-write-acl (subpath (param "JOB")))"#]);
    assert!(own.clone().all(|line| !line.contains("process-fork") && !line.contains("network") && !line.contains("mach-lookup")));
    assert!(text.ends_with(LAST));
}

#[test]
fn what_azci_puts_there_is_closed_after_the_folder_of_the_job_is_opened() {
    let rules = rules(Net::Door(1));
    assert!(rules.find("(deny file-write* (subpath (param \"SEEN\")))") > rules.find(&format!("(allow {OWN} (subpath (param \"JOB\")))")));
}

#[test]
fn the_folders_of_a_job_keep_their_places() {
    let rules = rules(Net::Closed);
    let stay = r#"(deny file-write-unlink (literal (param "JOB")) (literal (param "FILES")) (literal (param "HOME")) (literal (param "TEMPORARY0")))"#;
    // the last rule that fits counts
    assert!(rules.find(stay).unwrap() > rules.rfind(&format!("(allow {OWN}")).unwrap(), "{rules}");
}

#[test]
fn the_temporary_folder_of_a_person_is_never_opened() {
    let text = text(&Reach { temporary: Vec::new(), ..reach(Net::Closed) });
    assert!(!text.contains("TEMPORARY") && !text.contains("/var/folders"));
}
