//! The commands, run as the program runs them but against a storage in memory.

use std::fs;

use serde_json::Value;

use crate::{
    cli::{execute, exit_of, parse, Command, Flags, Output, Parts},
    mail::{
        storage::{Failure, Reach},
        test_storage::{bytes, Server, DOWN, SPACE},
        up::PassReport,
    },
    time::FixedClock,
};

const T0: u64 = 1_765_300_000;

fn run(server: &Server, command: &str) -> Output {
    let mut args: Vec<String> = command.split_whitespace().map(str::to_string).collect();
    let paths = &server.paths;
    for (flag, path) in [("--link", &paths.link), ("--spool", &paths.spool), ("--state", &paths.state)] {
        args.push(flag.to_string());
        args.push(path.to_str().unwrap().to_string());
    }
    let parts = Parts {
        clock: Box::new(FixedClock::new(T0)),
        opener: Box::new(server.storage.clone()),
    };
    execute(&parse(&args).unwrap(), parts)
}

#[test]
fn the_arguments_are_read_and_a_mistake_is_a_sentence() {
    let args = |text: &str| text.split_whitespace().map(str::to_string).collect::<Vec<_>>();
    let Ok(Command::Check(Flags { online, .. })) = parse(&args("check --online")) else {
        panic!()
    };
    assert!(online);
    for bad in ["", "frobnicate", "version", "check --link", "check --rules x", "once --key f"] {
        assert!(parse(&args(bad)).is_err(), "{bad}");
    }
}

#[test]
fn version_line_and_print_unit_say_what_the_install_step_needs() {
    assert_eq!(crate::cli::version_lines(), "LINK=2\n");
    let unit = run(&Server::new("cli-unit"), "print-unit").stdout;
    assert_eq!(unit, crate::units::SYNC);
    for line in [
        "ConditionPathExists=/etc/azlin/drive.json\n",
        "ExecStart=/usr/local/bin/azdrive sync run\n",
        "User=azlin-sync\n",
    ] {
        assert!(unit.contains(line), "{line}");
    }
}

#[test]
fn check_says_unchanged_needed_or_drift() {
    let server = Server::new("cli-check");
    let offline = run(&server, "check");
    assert_eq!(offline.stdout, format!("STORAGE=eu1\nSPACE={SPACE}\nAZ-STATE=unchanged\n"));
    assert_eq!((offline.code, server.storage.with(|s| s.keys.len())), (0, 0), "nobody is asked");
    let online = run(&server, "check --online");
    assert!(online.stdout.contains("SIGNED_IN=yes\n"), "{}", online.stdout);
    assert_eq!(online.code, 0);
    server.storage.with(|s| s.fails = Some(Failure::new(Reach::Refused, "storage-denied")));
    let denied = run(&server, "check --online");
    assert!(denied.stdout.ends_with("AZ-STATE=drift\nAZ-DRIFT=storage-denied\n"), "{}", denied.stdout);
    assert_eq!(denied.code, 2);
    fs::write(&server.paths.link, r#"{"version":1,"bucket":"b"}"#).unwrap();
    let older = run(&server, "check");
    assert_eq!((older.code, older.stdout.as_str()), (2, "AZ-STATE=drift\nAZ-DRIFT=link-bad:version\n"));
    fs::remove_file(&server.paths.link).unwrap();
    let missing = run(&server, "check");
    assert_eq!((missing.code, missing.stdout.as_str()), (2, "AZ-MISSING=link-missing\nAZ-STATE=needed\n"));
}

/// A new key is tried before it takes the place of the one in use.
#[test]
fn a_new_key_is_tried_from_its_own_file() {
    let server = Server::new("cli-key");
    let new = server.dir.join("new-key");
    let tried = run(&server, &format!("check --online --key {}", new.display()));
    assert_eq!(tried.code, 0, "{}", tried.stdout);
    assert_eq!(server.storage.with(|s| s.keys.clone()), vec![new]);
}

#[test]
fn once_uploads_and_exits_by_what_happened_and_status_reads_it_back() {
    let server = Server::new("cli-once");
    assert_eq!(run(&server, "status").stdout, "STATE=none\n");
    server.mail(1, &bytes(3000));
    let done = run(&server, "once");
    assert_eq!((done.code, done.stdout.as_str()), (0, "ACKED=1\nFAILED=0\n"));
    let status = run(&server, "status").stdout;
    for line in ["STATE=running\n", &format!("SPACE={SPACE}\n"), "PENDING_FILES=0\n", "ACKED=1\n", "ONLINE=yes\n"] {
        assert!(status.contains(line), "{line} is not in\n{status}");
    }
    let json: Value = serde_json::from_str(&run(&server, "status --json").stdout).unwrap();
    assert_eq!((json["version"].as_u64(), json["acked"].as_u64()), (Some(2), Some(1)));
    server.mail(2, &bytes(3001));
    server.storage.with(|s| s.fails = Some(DOWN));
    let down = run(&server, "once");
    assert_eq!((down.code, down.stdout.as_str()), (75, "ACKED=0\nFAILED=0\nAZ-ERROR=storage-down\n"));
    assert!(run(&server, "status").stdout.contains("ONLINE=no\n"));
    fs::remove_file(&server.paths.link).unwrap();
    let waiting = run(&server, "once");
    assert_eq!(waiting.code, 2);
    assert!(waiting.stdout.contains("AZ-WAITING=link-missing\n"));
    let too_few = PassReport {
        errors: vec!["too-few-receipts".to_string()],
        ..PassReport::default()
    };
    assert_eq!(exit_of(&too_few), 1);
}
