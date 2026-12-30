//! The commands, run as the program runs them but against the stand-in.

use std::fs;

use azlin_drop::Seeded;
use azlin_regbase::{new_key_suite, SignerPublic};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};

use crate::{
    cli::{execute, exit_of, parse, Command, Flags, Parts},
    engine::PassReport,
    fake_jmap::{FakeConnect, Stand, Where},
    rules::{mailbox_id, Backlog, MailboxRule, Rules},
    test_storage::{Receipts, Storage},
    testdir::TestDir,
    time::FixedClock,
};

fn args(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

struct Setup {
    dir: TestDir,
    stand: Stand,
    flags: Flags,
}

impl Setup {
    fn parts(&self) -> Parts {
        Parts {
            clock: Box::new(FixedClock::new(1_765_300_000)),
            connect: Box::new(FakeConnect {
                stand: self.stand.clone(),
            }),
            entropy: Box::new(Seeded::new(b"cli")),
            papers: Box::new(Receipts),
        }
    }

    fn run(&self, command: &str) -> crate::cli::Output {
        let mut line = args(command);
        for (flag, value) in [
            ("--rules", self.flags.rules.as_ref()),
            ("--drop", self.flags.drop_file.as_ref()),
            ("--spool", self.flags.spool.as_ref()),
            ("--state", self.flags.state.as_ref()),
        ] {
            line.push(flag.to_string());
            line.push(value.unwrap().to_string_lossy().to_string());
        }
        execute(&parse(&line).unwrap(), self.parts())
    }
}

fn setup() -> Setup {
    let dir = TestDir::new("cli");
    let stand = Stand::new();
    stand.add_account("anna@example.org", "pw");
    stand.deliver(
        "anna@example.org",
        Where::Inbox,
        b"Subject: old\r\n\r\ny\r\n",
        1_765_000_000,
    );
    let password_file = dir.join("anna.secret");
    fs::write(&password_file, "pw\n").unwrap();
    let rules = Rules::with_mailboxes(vec![MailboxRule {
        address: "anna@example.org".to_string(),
        login: "anna@example.org".to_string(),
        password_file: password_file.to_string_lossy().to_string(),
        delete_after_sync: true,
        delay_seconds: 0,
        backlog: Backlog::Undecided,
    }]);
    let flags = Flags {
        rules: Some(dir.join("rules.json")),
        drop_file: Some(dir.join("drop.json")),
        spool: Some(dir.join("spool")),
        state: Some(dir.join("state")),
        ..Flags::default()
    };
    fs::write(dir.join("rules.json"), rules.to_json()).unwrap();
    fs::write(dir.join("drop.json"), Storage::new(1).dropped.to_json()).unwrap();
    Setup { dir, stand, flags }
}

#[test]
fn the_arguments_are_read_and_a_mistake_is_a_sentence() {
    assert_eq!(parse(&args("print-unit")), Ok(Command::PrintUnit));
    let Ok(Command::Check(flags)) = parse(&args("check --rules /a/r.json --online")) else {
        panic!()
    };
    assert_eq!(
        (
            flags.rules.unwrap().to_string_lossy().to_string(),
            flags.online
        ),
        ("/a/r.json".to_string(), true)
    );
    let Ok(Command::Journal(flags)) = parse(&args("journal --tail 7")) else {
        panic!()
    };
    assert_eq!(flags.tail, Some(7));
    for bad in [
        "",
        "frobnicate",
        "check --rules",
        "version",
        "journal --tail many",
        "check --nonsense",
    ] {
        assert!(parse(&args(bad)).is_err(), "{bad}");
    }
}

#[test]
fn version_lines_and_print_unit_say_what_the_install_step_needs() {
    let s = setup();
    assert_eq!(
        crate::cli::version_lines(),
        "SUITES=5\nRULES=1\nDROP_FILE=1\n"
    );
    let unit = s.run("print-unit");
    assert_eq!(unit.stdout, crate::units::DELIVER);
    assert!(unit
        .stdout
        .contains("ConditionPathExists=/etc/azlin/drop.json"));
    assert!(unit
        .stdout
        .contains("ExecStart=/usr/local/bin/azdrive deliver run\n"));
    assert!(unit.stdout.contains("User=azlin-deliver\n"));
    assert!(unit.stdout.contains("IPAddressAllow=localhost"));
}

#[test]
fn check_says_unchanged_needed_or_drift_and_exits_zero_only_for_unchanged() {
    let s = setup();
    let out = s.run("check");
    assert_eq!(out.code, 0, "{}", out.stdout);
    assert!(
        out.stdout.ends_with("AZ-STATE=unchanged\n"),
        "{}",
        out.stdout
    );
    assert!(out.stdout.contains("DROP_SUITE=5\n") && out.stdout.contains("MAILBOXES=1\n"));
    let online = s.run("check --online");
    assert_eq!(online.code, 0, "{}", online.stdout);
    s.stand.set_down(true);
    let down = s.run("check --online");
    assert_eq!(down.code, 2);
    assert!(
        down.stdout.contains(&format!(
            "AZ-DRIFT=jmap-down:{}\n",
            mailbox_id("anna@example.org")
        )),
        "{}",
        down.stdout
    );
    assert!(down.stdout.contains("AZ-STATE=drift\n"));
    s.stand.set_down(false);
    fs::write(s.flags.rules.as_ref().unwrap(), "{\"version\":3}").unwrap();
    let bad = s.run("check");
    assert!(
        bad.stdout.contains("AZ-DRIFT=rules-bad:version\n"),
        "{}",
        bad.stdout
    );
    fs::remove_file(s.flags.rules.as_ref().unwrap()).unwrap();
    fs::remove_file(s.flags.drop_file.as_ref().unwrap()).unwrap();
    let missing = s.run("check");
    assert_eq!(missing.code, 2);
    assert!(
        missing.stdout.contains("AZ-MISSING=rules-missing\n")
            && missing.stdout.contains("AZ-MISSING=drop-file-missing\n")
    );
    assert!(
        missing.stdout.ends_with("AZ-STATE=needed\n"),
        "{}",
        missing.stdout
    );
}

#[test]
fn check_finds_a_drop_key_it_cannot_use_and_a_delete_rule_without_a_choice() {
    let s = setup();
    let drop_file = s.flags.drop_file.as_ref().unwrap();
    let mut file: Value = serde_json::from_slice(&fs::read(drop_file).unwrap()).unwrap();
    file["key"] = json!("AAkA"); // the suite 9, and one byte
    fs::write(drop_file, file.to_string()).unwrap();
    let out = s.run("check");
    assert!(
        out.stdout.contains("AZ-DRIFT=drop-suite-unknown:9\n"),
        "{}",
        out.stdout
    );
    let mut rules = Rules::parse(&fs::read(s.flags.rules.as_ref().unwrap()).unwrap())
        .unwrap()
        .rules;
    rules.mailboxes[0].backlog = Backlog::CopyDelete;
    rules.mailboxes[0].delete_after_sync = false;
    fs::write(s.flags.rules.as_ref().unwrap(), rules.to_json()).unwrap();
    let out = s.run("check");
    assert!(
        out.stdout.contains("AZ-DRIFT=delete-without-rule\n"),
        "{}",
        out.stdout
    );
}

#[test]
fn once_prints_counts_and_exits_by_what_happened() {
    let s = setup();
    let out = s.run("once");
    assert_eq!(out.code, 0, "{}", out.stdout);
    assert!(
        out.stdout.starts_with("NOTICED=0\nSEALED=0\n"),
        "{}",
        out.stdout
    );
    s.stand.set_down(true);
    let out = s.run("once");
    assert_eq!(out.code, 75, "{}", out.stdout);
    assert!(out.stdout.contains("AZ-ERROR=jmap-down:"));
    s.stand.set_down(false);
    fs::remove_file(s.flags.drop_file.as_ref().unwrap()).unwrap();
    let out = s.run("once");
    assert_eq!(out.code, 2);
    assert!(out.stdout.contains("AZ-WAITING=drop-file-missing\n"));
    assert_eq!(
        exit_of(&PassReport {
            errors: vec!["ack-bad:x".to_string()],
            ..PassReport::default()
        }),
        1
    );
}

#[test]
fn status_journal_and_backlog_read_what_the_pass_left() {
    let s = setup();
    assert_eq!(s.run("status").stdout, "STATE=none\n");
    s.run("once");
    let status = s.run("status");
    let suite = format!("DROP_SUITE={}\n", new_key_suite().0);
    assert!(
        status.stdout.contains("STATE=running\n") && status.stdout.contains(&suite),
        "{}",
        status.stdout
    );
    assert!(status
        .stdout
        .contains(&format!("MBX.{}.JMAP=ok\n", mailbox_id("anna@example.org"))));
    let json: Value = serde_json::from_str(&s.run("status --json").stdout).unwrap();
    assert_eq!(json["state"], "running");
    let journal = s.run("journal --tail 5");
    assert!(
        journal.stdout.contains("\"s\":\"baseline\""),
        "{}",
        journal.stdout
    );
    let backlog: Value = serde_json::from_str(&s.run("backlog").stdout).unwrap();
    assert_eq!(
        (
            backlog["mailboxes"][0]["inbox"].as_u64(),
            backlog["mailboxes"][0]["old"].as_u64()
        ),
        (Some(1), Some(1))
    );
    assert_eq!(backlog["mailboxes"][0]["backlog"], "undecided");
}

#[test]
fn hold_and_release_make_and_remove_the_flags() {
    let s = setup();
    let state = s.flags.state.clone().unwrap();
    assert_eq!(s.run("hold").stdout, "HOLD=on\n");
    assert!(state.join("hold").exists());
    assert_eq!(s.run("hold --mailbox anna@example.org").stdout, "HOLD=on\n");
    assert!(state
        .join(format!("hold.{}", mailbox_id("anna@example.org")))
        .exists());
    s.run("release --mailbox anna@example.org");
    assert!(!state
        .join(format!("hold.{}", mailbox_id("anna@example.org")))
        .exists());
    assert!(
        state.join("hold").exists(),
        "the flag of one mailbox does not release the rest"
    );
    assert_eq!(s.run("release").stdout, "HOLD=off\n");
    assert!(!state.join("hold").exists());
    // twice is fine
    assert_eq!(s.run("release").stdout, "HOLD=off\n");

    // a flag that cannot be removed still holds the mail, and the answer says so
    let one = state.join(format!("hold.{}", mailbox_id("anna@example.org")));
    std::fs::create_dir(&one).unwrap();
    for command in ["release", "release --mailbox anna@example.org"] {
        let said = s.run(command);
        assert_eq!(said.code, 1, "{command}");
        assert!(said.stdout.contains("state-unusable") && !said.stdout.contains("HOLD"));
    }
    drop(s.dir);
}

/// The app asks for this key when it makes the request for the mails: the storage takes files of this sender only.
#[test]
fn the_key_command_says_the_same_key_every_time_and_never_the_secret_one() {
    let s = setup();
    let first = s.run("key");
    assert_eq!(first.code, 0, "{}", first.stderr);
    let text = first.stdout.strip_prefix("SENDER=").unwrap().trim_end();
    SignerPublic::from_bytes(&STANDARD.decode(text).unwrap()).unwrap();
    s.run("once");
    assert_eq!(s.run("key").stdout, first.stdout);
    // a broken file is not replaced: the storage knows the key that was in it
    let file = s.flags.state.as_ref().unwrap().join("sender.key");
    fs::write(&file, "broken").unwrap();
    let said = s.run("key");
    assert_eq!(said.code, 1);
    assert!(said.stdout.contains("AZ-ERROR=sender-key-bad"), "{}", said.stdout);
    assert_eq!(fs::read(&file).unwrap(), b"broken");
}
