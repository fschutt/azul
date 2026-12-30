use super::*;
use crate::testkit::Scratch;

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

#[test]
fn every_command_of_the_help_has_its_own_help_with_a_usage_line_and_an_example() {
    for command in ["serve", "state", "logs", "health", "announce", "switch", "stop", "restart", "cross", "print-unit", "version"] {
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

/// The whole way of an update: a server whose sites had one user together, the small site of the runner, the mark, and the first site after it.
#[test]
fn the_sites_get_their_users_after_the_small_site_and_the_call() {
    let own = (rustix::process::getuid().as_raw(), rustix::process::getgid().as_raw());
    let numbers = range::Numbers { user: own.0, group: own.1, first: 5_000_000, count: 100 };
    let mut rig = crate::testkit::rig(crate::testkit::test_limits());
    let home = rig.ctx.home.clone();
    std::fs::create_dir_all(home.join("mounts/blog.test/db")).unwrap();
    std::sync::Arc::get_mut(&mut rig.ctx).unwrap().users = Users::open(&home, range::Began::With(numbers)).unwrap();
    let runner = crate::testkit::runner(&rig);
    let stands = || runner.state(None).unwrap()["crossing"]["stands"].as_str().map(str::to_string);
    assert_eq!(stands().as_deref(), Some("trying"));
    let refused = runner.add(crate::testkit::plan(&rig, 1, "", "")).unwrap_err();
    assert!(refused.status == 503 && refused.text.contains("azrun starts no site yet"), "{refused:?}");
    assert_eq!((runner.cross().unwrap_err().status, home.join("users").exists()), (409, false));
    // There is no engine here, so the small site fails: the server stays as it is.
    runner.try_before_the_crossing();
    assert_eq!(stands().as_deref(), Some("failed"));
    let refused = runner.cross().unwrap_err();
    assert!(refused.status == 409 && refused.text.starts_with("the sites keep one user: the small site"), "{refused:?}");
    assert!(!home.join("users").exists() && runner.context().users.is_before_the_crossing());
    // the mark itself
    runner.context().users.cross().unwrap();
    assert_eq!(std::fs::read_to_string(home.join("users")).unwrap(), "");
    assert!(!runner.context().users.is_before_the_crossing());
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
