//! The files and scripts of the mail to the drive: the shape of the three JSON files (checked against
//! the examples of the contract), the caps, that a secret is never in a shown script or in a look,
//! and that every script is valid shell and says what it should on a computer that has nothing yet.

use crate::{
    limits::Limits,
    server_files::{
        credentials_script, deliver_script, drive_script, mailbox_secret_path, parse_program_check, program_check_script, rules_script, Backlog, DriveCredentials,
        DriveLink, DropFile, DropKey, MailboxRule, Rules, ServerBinary, CREDENTIALS_FILE, DRIVE_FILE, DROP_FILE, RULES_FILE,
    },
    stalwart_plan::{parse_check, CheckState, Mode, Secret, StepId},
};

const SHA_X86: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const SHA_ARM: &str = "3333333333333333333333333333333333333333333333333333333333333333";
const TRIPLE: &str = "x86_64-unknown-linux-musl";

fn binary(name: &str, sha: &str, target: &str) -> ServerBinary {
    ServerBinary {
        name: name.to_string(),
        version: "0.2.0".to_string(),
        target: target.to_string(),
        url: format!("https://github.com/fschutt/azul/releases/download/server-tools-0.2.0/{name}-{target}"),
        sha256: sha.to_string(),
        size: 4_000_000,
        local_path: None,
    }
}

fn binaries() -> Vec<ServerBinary> {
    vec![binary("azdrive", SHA_X86, TRIPLE), binary("azdrive", SHA_ARM, "aarch64-unknown-linux-musl")]
}

fn link() -> DriveLink {
    DriveLink::new("d_1234", "https://storage.azlin.io", "auto", "d-1234")
}

fn drop_file() -> DropFile {
    DropFile::new("d_1234", DropKey { suite: 5, key_id: "0123456789abcdef0123456789abcdef".to_string(), public: "QUJDRA==".to_string() })
}

fn credentials() -> DriveCredentials {
    DriveCredentials {
        access_key_id: Secret::new("AKIAEXAMPLEKEYID"),
        secret_access_key: Secret::new("secret-access-key-that-must-stay-secret"),
        session_token: Some(Secret::new("session-token-that-must-stay-secret")),
        expires: 1_900_000_000,
    }
}

#[cfg(unix)]
fn assert_valid_shell(name: &str, script: &str) {
    use std::io::Write;
    let dir = azul_storage::testing::TempDir::new("files-shell");
    let path = dir.path().join("script.sh");
    std::fs::File::create(&path).unwrap().write_all(script.as_bytes()).unwrap();
    let out = std::process::Command::new("sh").arg("-n").arg(&path).output().unwrap();
    assert!(out.status.success(), "{name} is not valid shell: {}\n{script}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn the_examples_of_the_contract_are_read_as_our_types_and_written_back_with_the_same_fields() {
    let drive = r#"{ "version": 1, "drive": "d_1234", "endpoint": "https://storage.azlin.io", "region": "auto", "bucket": "d-1234", "path_style": true,
        "credentials": { "access_key_id": "...", "secret_access_key": "...", "session_token": null },
        "credentials_file": null, "credentials_expire": 1765324800 }"#;
    let parsed: DriveLink = serde_json::from_str(drive).unwrap();
    assert_eq!((parsed.drive.as_str(), parsed.credentials_expire), ("d_1234", Some(1_765_324_800)));
    let drop = r#"{ "version": 1, "drive": "d_1234", "drop": { "suite": 5, "key_id": "0123456789abcdef0123456789abcdef", "public": "QUJDRA==" } }"#;
    let parsed: DropFile = serde_json::from_str(drop).unwrap();
    assert_eq!((parsed.drive.as_str(), parsed.drop.suite), ("d_1234", 5));
    let rules = r#"{ "version": 1, "jmap": "http://127.0.0.1:8080", "poll_seconds": 20, "spool_max_bytes": 1073741824, "min_free_bytes": 536870912, "max_message_bytes": 52428800,
        "mailboxes": [ { "address": "anna@example.org", "login": "anna@example.org", "password_file": "/etc/azlin/mailboxes/anna@example.org.secret",
        "delete_after_sync": true, "delay_seconds": 86400, "backlog": "undecided" } ] }"#;
    let parsed: Rules = serde_json::from_str(rules).unwrap();
    assert_eq!(parsed.mailboxes[0].backlog, Backlog::Undecided);
    assert_eq!(parsed.max_message_bytes, 52_428_800);
    // what we write has the member names of the contract and nothing else
    let written: serde_json::Value = serde_json::from_str(&link().text(&Limits::default()).unwrap()).unwrap();
    let mut names: Vec<&str> = written.as_object().unwrap().keys().map(String::as_str).collect();
    names.sort_unstable();
    assert_eq!(names, vec!["bucket", "credentials", "credentials_expire", "credentials_file", "drive", "endpoint", "path_style", "region", "version"], "drive.json holds no drop key");
    assert!(written["credentials"].is_null(), "the file holds no secret");
    assert_eq!(written["credentials_file"], CREDENTIALS_FILE);
    let written: serde_json::Value = serde_json::from_str(&drop_file().text(&Limits::default()).unwrap()).unwrap();
    let mut names: Vec<&str> = written.as_object().unwrap().keys().map(String::as_str).collect();
    names.sort_unstable();
    assert_eq!(names, vec!["drive", "drop", "version"], "drop.json holds no endpoint and no credential");
    let rule = serde_json::to_value(MailboxRule { backlog: Backlog::CopyDelete, ..MailboxRule::new("a@b.org") }).unwrap();
    assert_eq!(rule["backlog"], "copy_delete");
}

#[test]
fn a_link_with_a_bad_field_is_refused_with_the_field() {
    let limits = Limits::default();
    let check = |change: &dyn Fn(&mut DriveLink), field: &str| {
        let mut bad = link();
        change(&mut bad);
        let error = bad.text(&limits).unwrap_err();
        assert_eq!(error.key, "azworkspace-drive-link-bad");
        assert_eq!(error.get("field"), Some(field));
    };
    check(&|l| l.endpoint = "http://storage.azlin.io".to_string(), "endpoint");
    check(&|l| l.endpoint = "https://a b".to_string(), "endpoint");
    check(&|l| l.bucket = "a/b".to_string(), "bucket");
    check(&|l| l.drive = String::new(), "drive");
    check(&|l| l.version = 2, "version");
    assert!(link().text(&limits).is_ok());
}

#[test]
fn a_drop_file_with_a_bad_field_is_refused_with_the_field() {
    let limits = Limits::default();
    let check = |change: &dyn Fn(&mut DropFile), field: &str| {
        let mut bad = drop_file();
        change(&mut bad);
        let error = bad.text(&limits).unwrap_err();
        assert_eq!(error.key, "azworkspace-drive-link-bad");
        assert_eq!(error.get("field"), Some(field));
    };
    check(&|d| d.drop.key_id = "xyz".to_string(), "drop.key_id");
    check(&|d| d.drop.public = "not base64!".to_string(), "drop.public");
    check(&|d| d.drop.public = String::new(), "drop.public");
    check(&|d| d.drive = "a b".to_string(), "drive");
    check(&|d| d.version = 2, "version");
    assert!(drop_file().text(&limits).is_ok());
    // the two files must name the same drive: a script is never made from a link and a key of two drives
    let other = DropFile::new("d_9999", drop_file().drop);
    assert_eq!(drive_script(&link(), &other, None, 0, Mode::Apply, &limits).unwrap_err().get("field"), Some("drop.drive"));
}

#[test]
fn the_rules_are_refused_when_they_could_delete_what_the_user_did_not_choose() {
    let limits = Limits::default();
    let mut rules = Rules { mailboxes: vec![MailboxRule::new("anna@example.org")], ..Rules::default() };
    assert!(rules.text(&limits).is_ok());
    // copy then delete needs the rule that deletes
    rules.mailboxes[0].backlog = Backlog::CopyDelete;
    rules.mailboxes[0].delete_after_sync = false;
    assert_eq!(rules.text(&limits).unwrap_err().key, "azworkspace-rules-delete-without-rule");
    rules.mailboxes[0].delete_after_sync = true;
    assert!(rules.text(&limits).is_ok());
    // a delay over 30 days, an address with a slash, a password file that is not the one of the address
    rules.mailboxes[0].delay_seconds = 31 * 24 * 3600;
    assert_eq!(rules.text(&limits).unwrap_err().get("field"), Some("mailboxes.delay_seconds"));
    rules.mailboxes[0].delay_seconds = 0;
    rules.mailboxes[0].password_file = "/etc/shadow".to_string();
    assert_eq!(rules.text(&limits).unwrap_err().get("field"), Some("mailboxes.password_file"));
    for bad in ["../x@example.org", "a/b@example.org", "no-at-sign", "a@b@c", "@example.org", "Anna@example.org", "a b@example.org"] {
        let rule = MailboxRule { address: bad.to_string(), login: bad.to_string(), password_file: mailbox_secret_path(bad), ..MailboxRule::new("x@y.org") };
        let rules = Rules { mailboxes: vec![rule], ..Rules::default() };
        assert_eq!(rules.text(&limits).unwrap_err().get("field"), Some("mailboxes.address"), "{bad}");
    }
    for poll in [0, 4, 3601] {
        assert_eq!(Rules { poll_seconds: poll, ..Rules::default() }.text(&limits).unwrap_err().get("field"), Some("poll_seconds"));
    }
    assert!(Rules { max_message_bytes: 65 * 1024 * 1024, ..Rules::default() }.text(&limits).is_err());
}

#[test]
fn the_deliver_script_pins_the_checksum_and_installs_the_two_units_after_the_program() {
    let script = deliver_script(&binaries(), TRIPLE, Mode::Apply).unwrap().script;
    assert!(script.contains(SHA_X86));
    assert!(!script.contains("3333333333333333"), "the program of the other CPU is not in it");
    assert_eq!(script.matches("want_program '").count(), 1, "one program");
    let program = script.find("want_program 'azdrive'").unwrap();
    let deliver_unit = script.find(&format!("want_unit azlin-deliver deliver 'azdrive' '{SHA_X86}'")).unwrap();
    let sync_unit = script.find(&format!("want_unit azlin-sync sync 'azdrive' '{SHA_X86}'")).unwrap();
    assert!(program < deliver_unit && deliver_unit < sync_unit, "the program, then the unit of each side");
    assert!(script.contains("AZ-ERROR=checksum:"), "a download that differs from the pin is refused");
    assert!(script.contains("print-unit"));
    assert!(!script.contains("systemctl enable") && !script.contains("systemctl start"), "installed, not started");
    assert!(!script.contains("azlin-deliver print-unit"), "the unit text comes from the one program: azdrive deliver print-unit");
    assert!(!script.contains("MODE=check"));
    let look = deliver_script(&binaries(), TRIPLE, Mode::Check).unwrap().script;
    assert_eq!(look.replacen("MODE=check\n", "", 1), script);
    let arm = deliver_script(&binaries(), "aarch64-unknown-linux-musl", Mode::Apply).unwrap().script;
    assert!(arm.contains(SHA_ARM) && !arm.contains(SHA_X86));
}

#[test]
fn the_deliver_script_makes_the_two_users_the_shared_group_and_the_folders_of_the_contract() {
    let script = deliver_script(&binaries(), TRIPLE, Mode::Apply).unwrap().script;
    assert!(script.contains("groupadd --system azlin"));
    assert!(script.contains("want_user azlin-deliver\nwant_user azlin-sync\n"));
    assert!(script.contains("--user-group") && script.contains("--groups azlin"), "a group of its own and the shared one");
    assert!(script.contains("want_dir 0755 root root /etc/azlin /var/lib/azlin\n"));
    assert!(script.contains("want_dir 0700 azlin-deliver azlin-deliver /etc/azlin/mailboxes /var/lib/azlin/state\n"));
    assert!(script.contains("want_dir 2770 azlin-deliver azlin /var/lib/azlin/spool\n"));
    assert!(script.contains("want_dir 0700 azlin-sync azlin-sync /var/lib/azlin/sync\n"));
    assert!(!script.contains("useradd --system --home-dir /var/lib/azlin --shell \"$NOLOGIN\" azlin"), "no user called azlin any more");
    // a look says what is missing or what drifted for the users, the group and the units
    let look = deliver_script(&binaries(), TRIPLE, Mode::Check).unwrap().script;
    for line in ["AZ-MISSING=group:azlin", "AZ-MISSING=user:$1", "AZ-DRIFT=group:$1", "AZ-MISSING=unit:$1", "AZ-MISSING=binary:$1"] {
        assert!(look.contains(line), "{line}");
    }
}

#[test]
fn a_binary_that_is_not_valid_is_refused_before_any_script_is_made() {
    let bad = |change: &dyn Fn(&mut ServerBinary)| {
        let mut list = binaries();
        change(&mut list[0]);
        deliver_script(&list, TRIPLE, Mode::Apply).unwrap_err()
    };
    assert_eq!(bad(&|b| b.sha256 = "abc".to_string()).get("field"), Some("sha256"));
    assert_eq!(bad(&|b| b.url = "http://example.org/x".to_string()).get("field"), Some("url"));
    assert_eq!(bad(&|b| b.url = "https://example.org/x'; rm -rf /; '".to_string()).get("field"), Some("url"));
    assert_eq!(bad(&|b| b.url = "https://example.org/$(id)".to_string()).get("field"), Some("url"));
    assert_eq!(bad(&|b| b.version = "0.1".to_string()).get("field"), Some("version"));
    assert_eq!(bad(&|b| b.size = 0).get("field"), Some("size"));
    assert_eq!(bad(&|b| b.size = 1 << 40).get("field"), Some("size"));
    // a program the app does not know is not installed
    assert_eq!(bad(&|b| b.name = "sh".to_string()).key, "azworkspace-deliver-binaries", "the list has no program of that name any more");
    assert_eq!(bad(&|b| b.name = "azlin-deliver".to_string()).key, "azworkspace-deliver-binaries", "azlin-deliver is no file of its own any more");
    // the program is needed for the CPU
    assert_eq!(deliver_script(&binaries()[..1], "aarch64-unknown-linux-musl", Mode::Apply).unwrap_err().key, "azworkspace-deliver-binaries");
    assert_eq!(deliver_script(&[], TRIPLE, Mode::Apply).unwrap_err().key, "azworkspace-deliver-binaries");
    assert_eq!(deliver_script(&binaries(), "riscv64-unknown-linux-musl", Mode::Apply).unwrap_err().key, "azworkspace-deliver-binaries");
}

#[test]
fn the_credential_is_never_in_a_look_or_in_a_shown_script() {
    let limits = Limits::default();
    let creds = credentials();
    let apply = drive_script(&link(), &drop_file(), Some(&creds), 1_800_000_000, Mode::Apply, &limits).unwrap();
    assert!(apply.script.contains("secret-access-key-that-must-stay-secret"), "the real script carries it, on the standard input of the shell");
    assert!(!apply.shown.contains("secret-access-key-that-must-stay-secret") && !apply.shown.contains("AKIAEXAMPLEKEYID") && !apply.shown.contains("session-token"));
    assert!(apply.shown.contains("***"));
    let look = drive_script(&link(), &drop_file(), Some(&creds), 1_800_000_000, Mode::Check, &limits).unwrap();
    assert!(!look.script.contains("secret-access-key") && !look.script.contains("AKIAEXAMPLEKEYID"), "a look never carries the credential, even when it is given");
    assert!(look.script.contains("credentials:expired"));
    let refresh = credentials_script(&creds).unwrap();
    assert!(refresh.script.contains("secret-access-key-that-must-stay-secret"));
    assert!(!refresh.shown.contains("secret-access-key") && !refresh.shown.contains("AKIAEXAMPLEKEYID"));
    assert_eq!(format!("{creds:?}"), "DriveCredentials(***)");
    for text in [&apply.script, &look.script, &refresh.script] {
        assert!(!text.contains("--password") && !text.contains("--secret"), "no secret is an argument of a command");
    }
}

#[test]
fn the_drive_step_writes_three_files_each_for_its_own_user_and_starts_both_units_last() {
    let limits = Limits::default();
    let script = drive_script(&link(), &drop_file(), Some(&credentials()), 0, Mode::Apply, &limits).unwrap().script;
    let link_put = script.find(&format!("put 0600 azlin-sync:azlin-sync '{DRIVE_FILE}'")).unwrap();
    let drop_put = script.find(&format!("put 0600 azlin-deliver:azlin-deliver '{DROP_FILE}'")).unwrap();
    let credential_put = script.find(&format!("put 0600 azlin-sync:azlin-sync '{CREDENTIALS_FILE}'")).unwrap();
    let units = script.find("systemctl enable --now").unwrap();
    assert!(link_put < units && drop_put < units && credential_put < units, "the units start after the files are there");
    assert!(script.contains("for u in azlin-deliver azlin-sync; do"));
    // the deliver side never gets the storage credential: no file it owns holds the endpoint or the credential
    let drop_text = script.split("<<'AZLIN_DROP_FILE'\n").nth(1).unwrap().split("\nAZLIN_DROP_FILE\n").next().unwrap();
    assert!(drop_text.contains("\"drop\"") && !drop_text.contains("endpoint") && !drop_text.contains("secret"), "{drop_text}");
    let link_text = script.split("<<'AZLIN_DRIVE_LINK'\n").nth(1).unwrap().split("\nAZLIN_DRIVE_LINK\n").next().unwrap();
    assert!(!link_text.contains("\"drop\"") && !link_text.contains("key_id"), "{link_text}");
}

#[test]
fn the_sync_rule_step_writes_the_file_and_restarts_the_sync_only_when_it_changed() {
    let limits = Limits::default();
    let rules = Rules { mailboxes: vec![MailboxRule::new("anna@example.org")], ..Rules::default() };
    let script = rules_script(&rules, Mode::Apply, &limits).unwrap();
    assert_eq!(script.id, StepId::SyncRule);
    assert!(script.script.contains(&format!("put 0600 azlin-deliver:azlin-deliver '{RULES_FILE}'")));
    assert!(script.script.contains("\"$CHANGED\" = 1 ] && $SUDO systemctl is-active --quiet azlin-deliver.service"));
    assert!(script.script.contains(&mailbox_secret_path("anna@example.org")));
    let look = rules_script(&rules, Mode::Check, &limits).unwrap().script;
    assert_eq!(look.replacen("MODE=check\n", "", 1), script.script);
}

#[cfg(unix)]
#[test]
fn every_script_of_the_mail_to_the_drive_is_valid_shell() {
    let limits = Limits::default();
    for mode in [Mode::Apply, Mode::Check] {
        assert_valid_shell("deliver", &deliver_script(&binaries(), TRIPLE, mode).unwrap().script);
        assert_valid_shell("drive", &drive_script(&link(), &drop_file(), Some(&credentials()), 1_800_000_000, mode, &limits).unwrap().script);
        let rules = Rules { mailboxes: vec![MailboxRule::new("anna@example.org")], ..Rules::default() };
        assert_valid_shell("rules", &rules_script(&rules, mode, &limits).unwrap().script);
    }
    assert_valid_shell("credentials", &credentials_script(&credentials()).unwrap().script);
    assert_valid_shell("program check", &program_check_script(false));
    assert_valid_shell("program check online", &program_check_script(true));
}

#[cfg(unix)]
#[test]
fn a_look_at_a_computer_with_nothing_of_it_says_needed_and_writes_nothing() {
    if std::path::Path::new("/etc/azlin").exists() || std::path::Path::new("/usr/local/bin/azdrive").exists() {
        return;
    }
    let limits = Limits::default();
    let rules = Rules { mailboxes: vec![MailboxRule::new("anna@example.org")], ..Rules::default() };
    let looks = [
        deliver_script(&binaries(), TRIPLE, Mode::Check).unwrap().script,
        drive_script(&link(), &drop_file(), None, 1_800_000_000, Mode::Check, &limits).unwrap().script,
        rules_script(&rules, Mode::Check, &limits).unwrap().script,
    ];
    for script in looks {
        let out = std::process::Command::new("sh").arg("-c").arg(&script).output().unwrap();
        assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
        let report = parse_check(&String::from_utf8_lossy(&out.stdout), &limits);
        assert_eq!(report.state, Some(CheckState::Needed), "{report:?}");
        assert!(!report.missing.is_empty());
    }
    assert!(!std::path::Path::new("/etc/azlin").exists(), "a look creates nothing");
}

#[test]
fn what_the_two_sides_say_is_read_with_their_codes() {
    let limits = Limits::default();
    let text = "AZ-DRIFT=rules-bad:jmap\nAZ-DRIFT=storage-down\nSTATE-deliver=drift\nSTATE-sync=unchanged\n";
    let check = parse_program_check(text, &limits);
    assert_eq!((check.deliver.as_deref(), check.sync.as_deref()), (Some("drift"), Some("unchanged")));
    assert_eq!(check.codes, vec!["rules-bad:jmap", "storage-down"]);
    let none = parse_program_check("STATE-deliver=none\nSTATE-sync=wrong\n", &limits);
    assert_eq!((none.deliver, none.sync), (None, None), "no state, or a state that is not one, is no answer");
    let script = program_check_script(true);
    assert!(script.contains("check --online"));
    assert!(script.contains("run_check deliver azlin-deliver\nrun_check sync azlin-sync\n"), "each side runs as its own user");
    assert!(script.contains("\"$1\" check") && script.contains("azdrive"), "azdrive deliver check, azdrive sync check");
    assert!(!program_check_script(false).contains("--online"));
}
