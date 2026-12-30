use super::*;
use crate::testkit::Scratch;

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

#[test]
fn every_command_of_the_help_has_its_own_help_with_a_usage_line_and_an_example() {
    for command in ["serve", "state", "logs", "health", "announce", "switch", "stop", "restart", "print-unit", "give-back", "version"] {
        let text = help_for(command).unwrap_or_else(|| panic!("{command} has no help"));
        assert!(text.contains("usage"), "{command}: {text}");
        assert!(HELP.contains(&format!("azrun {command}")), "{command} is in the list of commands");
    }
    assert!(help_for("unknown").is_none());
}

#[test]
fn an_unknown_flag_is_named_with_the_flags_of_the_command() {
    let error = Flags::parse("state", &words("--socket /a --bogus 1"), &["--socket", "--site"], &[]).err().unwrap();
    assert!(error.contains("--bogus is no flag of this command") && error.contains("--socket, --site") && error.contains("azrun help state"), "{error}");
    let error = Flags::parse("state", &words("--socket"), &["--socket"], &[]).err().unwrap();
    assert!(error.contains("--socket needs a value"), "{error}");
}

#[test]
fn flags_and_switches_are_read_and_the_last_value_of_a_flag_wins() {
    let flags = Flags::parse("serve", &words("--home /h --set a=1 --set b=2 --home /i --author-files"), SERVE_FLAGS, SERVE_SWITCHES).unwrap();
    assert_eq!(flags.one("--home"), Some("/i"));
    assert_eq!(flags.all("--set"), vec!["a=1", "b=2"]);
    assert!(flags.switch("--author-files") && !flags.switch("--no-sandbox-for-tests"));
}

#[test]
fn serve_says_what_is_missing_before_it_starts_anything() {
    let mut out = Vec::new();
    let error = serve(&words("--engine /x"), range::Began::AsOne, &mut out).unwrap_err();
    assert!(error.contains("--home DIR is needed"), "{error}");
    let error = serve(&words("--home relative/dir --engine /x"), range::Began::AsOne, &mut out).unwrap_err();
    assert!(error.contains("absolute path"), "{error}");
    let scratch = Scratch::new("cli");
    let home = scratch.path().display().to_string();
    let error = serve(&words(&format!("--home {home}")), range::Began::AsOne, &mut out).unwrap_err();
    assert!(error.contains("--engine PATH is needed"), "{error}");
    let error = serve(&words(&format!("--home {home} --engine /nowhere/wasmer")), range::Began::AsOne, &mut out).unwrap_err();
    assert!(error.contains("is not a file"), "{error}");
    let error = serve(&words(&format!("--home {home} --engine /nowhere --set instances=0 --no-sandbox-for-tests")), range::Began::AsOne, &mut out).unwrap_err();
    assert!(error.contains("instances: 0 is outside 1 to 256"), "{error}");
    let error = serve(&words(&format!("--home {home} --set nonsense=1 --no-sandbox-for-tests")), range::Began::AsOne, &mut out).unwrap_err();
    assert!(error.contains("nonsense is no setting of azrun"), "{error}");
    assert!(out.is_empty(), "no text was printed as if the runner had started");
}

/// The update calls it with a range. A person who leaves that out hears the whole line.
#[test]
fn giving_back_needs_a_range_and_a_home_that_no_runner_works_in() {
    let scratch = Scratch::new("cli-give-back");
    let args = words(&format!("--home {}", scratch.path().display()));
    let error = give_back(&args, range::Began::AsOne, &mut Vec::new()).unwrap_err();
    assert!(error.contains("azrun as-service USER give-back --home DIR"), "{error}");
    let numbers = range::Numbers { user: rustix::process::getuid().as_raw(), group: rustix::process::getgid().as_raw(), first: 5_000_000, count: 10 };
    let works = leftover::claim(scratch.path()).unwrap();
    let error = give_back(&args, range::Began::With(numbers), &mut Vec::new()).unwrap_err();
    assert!(error.contains("the home of another azrun that runs"), "{error}");
    drop(works);
    let mut out = Vec::new();
    give_back(&args, range::Began::With(numbers), &mut out).unwrap();
    assert_eq!(String::from_utf8(out).unwrap(), "azrun: 0 files and folders of the sites belong to azrun again\n");
}

#[test]
fn the_calls_name_the_flag_they_miss_and_a_socket_that_is_not_there() {
    let mut out = Vec::new();
    assert!(call_state(&[], &mut out).unwrap_err().contains("--socket PATH is needed"));
    let scratch = Scratch::new("cli-calls");
    let socket = scratch.path().join("none").display().to_string();
    assert!(call_logs(&words(&format!("--socket {socket}")), &mut out).unwrap_err().contains("--site HOST is needed"));
    assert!(call_target("switch", &words(&format!("--socket {socket} --site a.test")), &mut out).unwrap_err().contains("--version N is needed"));
    let error = call_health(&words(&format!("--socket {socket}")), &mut out).unwrap_err();
    assert!(error.contains("none") && error.contains("is azrun running"), "{error}");
    assert!(call_announce(&words(&format!("--socket {socket} --site a.test --version 1 --dir /nowhere/dir")), &mut out).unwrap_err().contains("--dir"));
}

#[test]
fn help_flag_prints_the_help_of_the_command_and_nothing_else_happens() {
    let mut out = Vec::new();
    call_state(&words("--help"), &mut out).unwrap();
    assert!(String::from_utf8(out).unwrap().contains("usage\n  azrun state --socket PATH"));
}

#[test]
fn print_unit_prints_the_unit_of_the_default_runner_or_of_an_instance_and_refuses_a_bad_path() {
    let mut out = Vec::new();
    print_unit(&[], &mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("ExecStart=/usr/local/bin/azrun serve --home /var/lib/azrun --engine /var/lib/azrun/engine/wasmer"), "{text}");
    let mut out = Vec::new();
    print_unit(&words("--instance shop"), &mut out).unwrap();
    assert!(String::from_utf8(out).unwrap().contains("User=azrun-shop"));
    let error = print_unit(&words("--binary /opt/a%b"), &mut Vec::new()).unwrap_err();
    assert!(error.contains("must be an absolute path"), "{error}");
    let error = print_unit(&words("--instance Bad"), &mut Vec::new()).unwrap_err();
    assert!(error.contains("an instance name is from 1 to 24"), "{error}");
}
