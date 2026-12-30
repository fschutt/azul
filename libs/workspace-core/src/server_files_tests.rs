//! The script that brings the program of the mail copy to a server: it is valid shell, it installs only what is pinned, and a look changes nothing.

use crate::{
    limits::Limits,
    server_files::{deliver_script, ServerBinary},
    stalwart_plan::{parse_check, CheckState, Mode},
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
    let again = script.find("systemctl try-restart azlin-deliver.service azlin-sync.service").expect("a side that runs gets the new program");
    assert!(sync_unit < again && script.find("systemctl daemon-reload").is_some_and(|reload| reload < again), "after the units are written and read");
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
    assert!(script.contains("want_dir 0711 root root /etc/azlin/mailboxes\nwant_dir 0700 azlin-deliver azlin-deliver /var/lib/azlin/state\n"));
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

#[cfg(unix)]
#[test]
fn the_script_is_valid_shell() {
    for mode in [Mode::Apply, Mode::Check] {
        assert_valid_shell("deliver", &deliver_script(&binaries(), TRIPLE, mode).unwrap().script);
    }
}

#[cfg(unix)]
#[test]
fn a_look_at_a_computer_with_nothing_of_it_says_needed_and_writes_nothing() {
    if std::path::Path::new("/etc/azlin").exists() || std::path::Path::new("/usr/local/bin/azdrive").exists() {
        return;
    }
    let script = deliver_script(&binaries(), TRIPLE, Mode::Check).unwrap().script;
    let out = std::process::Command::new("sh").arg("-c").arg(&script).output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    let report = parse_check(&String::from_utf8_lossy(&out.stdout), &Limits::default());
    assert_eq!(report.state, Some(CheckState::Needed), "{report:?}");
    assert!(!report.missing.is_empty());
    assert!(!std::path::Path::new("/etc/azlin").exists(), "a look creates nothing");
}
