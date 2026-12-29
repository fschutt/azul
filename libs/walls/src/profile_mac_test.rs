use super::*;

#[test]
fn the_beginning_names_all_that_it_opens_but_these() {
    assert_eq!(checked(START), Ok(()));
    assert_eq!(checked(SOCKETS), Ok(()));
    assert!(START.starts_with("(version 3)\n(deny default)\n"));
    // the last three go when the list of calls has run on a Mac
    assert_eq!(open_as_a_whole(START), ["mach-bootstrap", "syscall-unix", "syscall-mach", "syscall-mig"]);
    assert!(open_as_a_whole(SOCKETS).is_empty());
}

#[test]
fn the_beginning_opens_no_service_no_folder_of_a_person_and_no_list_of_processes() {
    for word in ["mach-lookup", "mach-register", "/Users", "/private", "kern.proc", "network", "file-write*", "process-exec", "process-fork", "dynamic-code-generation"] {
        assert!(!START.contains(word), "{word}");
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
