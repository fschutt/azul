use super::*;

/// The profile without its comments.
fn rules(net: Net) -> String {
    text(net).lines().filter(|line| !line.starts_with(';')).collect::<Vec<_>>().join("\n")
}

#[test]
fn a_profile_begins_closed_and_its_brackets_match() {
    for net in [Net::Closed, Net::Door(8123)] {
        let rules = rules(net);
        assert!(rules.starts_with("(version 1)\n(deny default)\n"));
        let mut open = 0i32;
        for c in rules.chars() {
            open += match c { '(' => 1, ')' => -1, _ => 0 };
            assert!(open >= 0);
        }
        assert_eq!((open, rules.matches('"').count() % 2), (0, 0));
    }
}

#[test]
fn what_is_closed_comes_after_what_opens_it() {
    let rules = rules(Net::Closed);
    let at = |what: &str| rules.find(what).unwrap_or_else(|| panic!("{what}"));
    assert!(at("(import \"system.sb\")") < at("(deny mach-lookup"));
    assert!(at("(import \"system.sb\")") < at("(deny sysctl-read"));
    assert!(at("(allow process-exec* file-read* file-write*") < at("(deny file-write-setugid)"));
    let after = &rules[at("(deny mach-lookup")..];
    assert!(!after.contains("(allow mach-lookup") && !after.contains("(allow sysctl-read") && !after.contains("(import"));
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
    let folder = Path::new("/private/x\")(allow default)(\"");
    let words = words(folder, Net::Closed);
    let text = words.last().and_then(|word| word.to_str()).unwrap();
    assert!(!text.contains("allow default"));
    assert_eq!(words[2], OsString::from("JOB=/private/x\")(allow default)(\""));
    assert_eq!(words[0], PROGRAM);
    let command = command(&words).unwrap();
    assert_eq!((command.get_program(), command.get_args().count()), (std::ffi::OsStr::new(PROGRAM), 4));
}
