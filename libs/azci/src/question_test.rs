use super::*;

fn sh(line: &str) -> Option<String> {
    answer(Program::file("/bin/sh"), &["-c", line])
}

#[test]
fn only_a_program_that_ended_well_has_answered() {
    assert_eq!(sh("echo v24.0.1; echo loud >&2"), Some("v24.0.1\n".to_string()));
    assert_eq!(sh("echo v24.0.1; exit 3"), None);
    assert_eq!(answer(Program::file("/no/such/program"), &[]), None);
    assert_eq!(answer_to_text(Program::file("/bin/cat"), &[], "a key"), Some("a key".to_string()));
}

/// The token of a job stands in the variables of azci, and `node` on the `PATH` of the job can be a file of the repository.
#[test]
fn a_program_that_is_asked_gets_no_variable_of_a_job() {
    let named = sh("env").unwrap();
    // `sh` sets some by itself
    let of_sh = ["PWD", "OLDPWD", "SHLVL", "_", "__CF_USER_TEXT_ENCODING"];
    for name in named.lines().filter_map(|line| line.split_once('=')).map(|(name, _)| name) {
        assert!(SYSTEM.contains(&name) || of_sh.contains(&name), "{name}");
    }
}
