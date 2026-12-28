use super::*;

fn reach(net: Net) -> Reach {
    Reach { job: "/private/j/job-1".into(), seen: "/private/j/job-1/seen".into(), tools: "/Library/Developer/CommandLineTools".into(), temporary: vec!["/private/var/folders/zz/x/T".into()], net }
}

/// The profile without its comments.
fn rules(net: Net) -> String {
    text(&reach(net)).lines().filter(|line| !line.starts_with(';')).collect::<Vec<_>>().join("\n")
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
    assert!(rules.ends_with("(deny file-write-setugid)") && self::rules(Net::Door(1)).ends_with("(deny file-write-setugid)"));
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
    let odd = "/private/x\")(allow default)(\"";
    let words = words(&Reach { job: odd.into(), seen: odd.into(), tools: odd.into(), temporary: vec![odd.into()], net: Net::Closed });
    let text = words.last().and_then(|word| word.to_str()).unwrap();
    assert!(!text.contains("allow default"));
    for name in ["JOB", "SEEN", "TOOLS", "TEMPORARY0"] {
        assert!(words.contains(&OsString::from(format!("{name}={odd}"))) && text.contains(&format!("(param \"{name}\")")), "{name}");
    }
    assert_eq!(command(&words).unwrap().get_program(), std::ffi::OsStr::new(PROGRAM));
}

#[test]
fn what_azci_puts_there_is_closed_after_the_folder_of_the_job_is_opened() {
    let rules = rules(Net::Door(1));
    assert!(rules.find("(deny file-write* (subpath (param \"SEEN\")))") > rules.find("(allow process-exec* file-read* file-write* file-map-executable (subpath (param \"JOB\")))"));
}

#[test]
fn the_temporary_folder_of_a_person_is_never_opened() {
    let text = text(&Reach { temporary: Vec::new(), ..reach(Net::Closed) });
    assert!(!text.contains("TEMPORARY") && !text.contains("/var/folders"));
}
