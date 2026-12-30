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
    // a text without a value for one of its names is refused by macOS, and no job starts
    assert!(!text.contains("(param \"OTHER0\")"), "{text}");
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
    let (opens, closes) = (r#"(allow file-read* file-test-existence file-write* (subpath (param "JOB")))"#, r#"(deny file-write-create file-write-data file-write-owner file-write-unlink file-write-xattr (subpath (param "JOB")))"#);
    assert_eq!(writes, [opens, closes], "the last rule that fits counts");
    assert!(own.clone().all(|line| !line.contains("process-fork") && !line.contains("network") && !line.contains("mach-lookup")));
    assert!(text.ends_with(LAST));
}

#[test]
fn what_azci_puts_there_is_closed_after_the_folder_of_the_job_is_opened() {
    let rules = rules(Net::Door(1));
    assert!(rules.find("(deny file-write* (subpath (param \"SEEN\")))") > rules.find(&format!("(allow {OWN} (subpath (param \"JOB\")))")));
}

/// macOS tells the job user this folder as `/var/folders/zz/x/T`, and asks the profile for the path as a program writes it.
#[test]
fn the_folder_for_temporary_files_has_its_short_name_too() {
    let (text, words) = (text(&reach(Net::Closed)), words(&reach(Net::Closed)));
    assert!(words.contains(&OsString::from("OTHER0=/var/folders/zz/x/T")) && text.contains(&rule_of_another_name("OTHER0")), "{text}");
    assert_eq!((words.iter().filter(|word| word.to_string_lossy().starts_with("OTHER")).count(), text.contains("OTHER1")), (1, false));
}

/// The settings of the shells and the authorities for TLS, by the names that programs write.
#[test]
fn the_files_of_the_system_have_their_short_names_too() {
    for name in ["etc/ssl", "etc/hosts", "etc/shells", "etc/bashrc", "etc/profile", "etc/zshenv", "etc/zprofile", "etc/zshrc", "etc/paths", "etc/paths.d", "etc/localtime", "var/select", "var/db/timezone", "var/db/xcode_select_link"] {
        assert!(JOB.contains(&format!("\"/{name}\"")) && JOB.contains(&format!("\"/private/{name}\"")), "{name}");
    }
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
