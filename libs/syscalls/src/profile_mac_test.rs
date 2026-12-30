use super::*;

#[test]
fn the_beginning_names_all_that_it_opens_but_these() {
    assert_eq!(checked(START), Ok(()));
    assert_eq!(checked(SOCKETS), Ok(()));
    assert!(START.starts_with("(version 3)\n(deny default)\n"));
    assert_eq!(open_as_a_whole(START), ["mach-bootstrap"]);
    assert!(open_as_a_whole(SOCKETS).is_empty());
}

#[test]
fn the_beginning_opens_no_service_no_folder_of_a_person_and_no_list_of_processes() {
    let rules: String = START.lines().filter(|line| !line.starts_with(';')).map(|line| format!("{line}\n")).collect();
    assert_eq!(rules.matches("process-info*").count(), rules.matches("(allow process-info* (target self))").count());
    for word in ["mach-lookup", "mach-register", "/Users", "/private", "kern.proc", "network", "file-write*", "process-exec", "process-fork", "dynamic-code-generation"] {
        assert!(!rules.contains(word), "{word}");
    }
}

/// The names are those of the calls in the source of the engine. That they are enough only a start of the engine on a Mac shows.
#[test]
fn the_engine_copies_a_handle_syncs_a_file_and_shares_its_memory() {
    assert_eq!(checked(ENGINE), Ok(()));
    assert_eq!(open_as_a_whole(ENGINE), ["dynamic-code-generation"]);
    let rules: String = ENGINE.lines().filter(|line| !line.starts_with(';')).collect();
    for name in ["F_DUPFD_CLOEXEC", "F_GETFL", "F_SETFL", "F_FULLFSYNC", "SYS_shm_open", "SYS_shm_unlink"] {
        assert_eq!(rules.matches(name).count(), 1, "{name}");
        assert!(!START.contains(&format!("{name} ")), "{name} is open for all already");
    }
}

#[test]
fn a_rule_without_a_name_is_found() {
    assert_eq!(open_as_a_whole("(allow process-fork)\n(allow file-read*\n  (literal \"/\"))\n(allow signal)"), ["process-fork", "signal"]);
}

#[test]
fn a_broken_text_is_told() {
    for (text, says) in [("(a", "not closed"), ("a)", "never opened"), ("(a \")\")\")", "partner"), ("(import \"system.sb\")", "import")] {
        assert!(checked(text).is_err_and(|why| why.contains(says)), "{text}");
    }
    // a bracket in a name and one in a remark count for neither side
    assert_eq!(checked("; (\n(a \"(\")"), Ok(()));
}
