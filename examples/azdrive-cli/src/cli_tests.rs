//! The commands, run as the program runs them but against a bucket in memory.

use std::fs;

use azul_storage::DriveError;
use serde_json::{json, Value};

use crate::{
    cli::{execute, exit_of, parse, Command, Flags, Parts},
    mem_drive_tests::MemOpener,
    testdir::TestDir,
    time::FixedClock,
    upload::PassReport,
};

const T0: u64 = 1_765_300_000;

struct Setup {
    dir: TestDir,
    opener: MemOpener,
}

fn setup() -> Setup {
    let dir = TestDir::new("cli");
    fs::create_dir_all(dir.join("spool")).unwrap();
    let link = json!({ "version": 1, "drive": "d_9", "endpoint": "https://storage.example.org", "region": "auto", "bucket": "d-9",
                       "credentials": { "access_key_id": "AK", "secret_access_key": "SK" }, "credentials_expire": T0 + 1000 });
    fs::write(dir.join("drive.json"), link.to_string()).unwrap();
    Setup {
        dir,
        opener: MemOpener::default(),
    }
}

impl Setup {
    fn run(&self, command: &str) -> crate::cli::Output {
        let mut args: Vec<String> = command.split_whitespace().map(str::to_string).collect();
        for (flag, name) in [
            ("--link", "drive.json"),
            ("--spool", "spool"),
            ("--state", "state"),
        ] {
            args.push(flag.to_string());
            args.push(self.dir.join(name).to_string_lossy().to_string());
        }
        let parts = Parts {
            clock: Box::new(FixedClock::new(T0)),
            opener: Box::new(self.opener.clone()),
        };
        execute(&parse(&args).unwrap(), parts)
    }
}

#[test]
fn the_arguments_are_read_and_a_mistake_is_a_sentence() {
    let args = |t: &str| t.split_whitespace().map(str::to_string).collect::<Vec<_>>();
    assert_eq!(parse(&args("version")), Ok(Command::Version));
    let Ok(Command::Check(Flags { online, .. })) = parse(&args("check --online")) else {
        panic!()
    };
    assert!(online);
    for bad in ["", "frobnicate", "check --link", "check --rules x"] {
        assert!(parse(&args(bad)).is_err(), "{bad}");
    }
}

#[test]
fn version_and_print_unit_say_what_the_install_step_needs() {
    let s = setup();
    let version = s.run("version");
    assert!(
        version.stdout.starts_with("azdrive 0.1.0\n") && version.stdout.contains("LINK=1\n"),
        "{}",
        version.stdout
    );
    let unit = s.run("print-unit");
    assert_eq!(unit.stdout, crate::units::AZDRIVE);
    assert!(
        unit.stdout
            .contains("ConditionPathExists=/etc/azlin/drive.json")
            && unit.stdout.contains("ExecStart=/usr/local/bin/azdrive run")
    );
}

#[test]
fn check_says_unchanged_needed_or_drift() {
    let s = setup();
    let out = s.run("check");
    assert_eq!(out.code, 0, "{}", out.stdout);
    assert!(
        out.stdout.contains("DRIVE=d_9\n")
            && out
                .stdout
                .contains(&format!("CREDENTIALS_EXPIRE={}\n", T0 + 1000))
            && out.stdout.ends_with("AZ-STATE=unchanged\n"),
        "{}",
        out.stdout
    );
    let online = s.run("check --online");
    assert_eq!(online.code, 0, "{}", online.stdout);
    s.opener.drive.with(|d| d.faults.put = None);
    fs::write(s.dir.join("drive.json"), json!({ "version": 1, "endpoint": "https://x.example", "bucket": "b", "credentials": { "access_key_id": "a", "secret_access_key": "b" }, "credentials_expire": T0 }).to_string()).unwrap();
    let expired = s.run("check");
    assert_eq!(expired.code, 2);
    assert!(
        expired.stdout.contains("AZ-DRIFT=credentials-expired\n")
            && expired.stdout.contains("AZ-STATE=drift\n"),
        "{}",
        expired.stdout
    );
    fs::remove_file(s.dir.join("drive.json")).unwrap();
    let missing = s.run("check");
    assert_eq!(missing.code, 2);
    assert!(
        missing.stdout.contains("AZ-MISSING=link-missing\n")
            && missing.stdout.ends_with("AZ-STATE=needed\n"),
        "{}",
        missing.stdout
    );
}

#[test]
fn once_uploads_and_exits_by_what_happened_and_status_reads_it_back() {
    let s = setup();
    fs::write(
        s.dir.join(&format!("spool/{}.azx", "ab".repeat(16))),
        vec![7u8; 3000],
    )
    .unwrap();
    let out = s.run("once");
    assert_eq!(out.code, 0, "{}", out.stdout);
    assert!(
        out.stdout.starts_with("UPLOADED=1\nACKED=1\nFAILED=0\n"),
        "{}",
        out.stdout
    );
    let status = s.run("status");
    assert!(
        status.stdout.contains("STATE=running\n")
            && status.stdout.contains("ACKED=1\n")
            && status.stdout.contains("ONLINE=yes\n"),
        "{}",
        status.stdout
    );
    let both: Value = serde_json::from_str(&s.run("status --json").stdout).unwrap();
    assert_eq!(both["azdrive"]["acked"], 1);
    assert!(both["deliver"].is_null());
    fs::write(
        s.dir.join(&format!("spool/{}.azx", "cd".repeat(16))),
        vec![8u8; 3000],
    )
    .unwrap();
    s.opener
        .drive
        .with(|d| d.faults.put = Some(DriveError::Transport("refused".to_string())));
    let down = s.run("once");
    assert_eq!(down.code, 75, "{}", down.stdout);
    assert!(down.stdout.contains("AZ-ERROR=storage-down\n"));
    fs::remove_file(s.dir.join("drive.json")).unwrap();
    let waiting = s.run("once");
    assert_eq!(waiting.code, 2);
    assert!(waiting.stdout.contains("AZ-WAITING=link-missing\n"));
    assert_eq!(
        exit_of(&PassReport {
            errors: vec!["readback-mismatch".to_string()],
            ..PassReport::default()
        }),
        1
    );
    assert_eq!(s.run("status").code, 0);
}
