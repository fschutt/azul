//! The local path mode of the `Deliver` step: a program on the machine of the app is compared with
//! its entry, copied to a stage folder on the server, installed from there, and the folder is
//! removed at the end, also when the step fails. Nothing is sent when the file differs.

use std::{fs, path::PathBuf, sync::Mutex, time::Duration};

use azul_crypto::hash::{hash, HashAlg};
use azul_storage::testing::TempDir;

use crate::{
    limits::Limits,
    server_files::{deliver_script, deliver_script_staged, local_file, stage_path_ok, ServerBinary},
    ssh::{HostKey, Output, SshTransport, Target},
    stalwart_plan::{CheckState, Mode, StepState},
    stalwart_ssh::{apply_deliver, check_deliver},
    words::{Outcome, Words},
};

const TRIPLE: &str = "x86_64-unknown-linux-musl";
const STAGE: &str = "/tmp/azlin-stage.Ab12Cd34";

fn sha_of(bytes: &[u8]) -> String {
    hash(HashAlg::Sha256, bytes).bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// A list whose entries are files in `dir`: `(name, bytes)`.
fn local_list(dir: &TempDir) -> Vec<ServerBinary> {
    let files = [("azlin-deliver", b"deliver program".to_vec()), ("azdrive", b"drive program, a bit longer".to_vec())];
    files
        .iter()
        .map(|(name, bytes)| {
            fs::write(dir.path().join(name), bytes).unwrap();
            ServerBinary {
                name: (*name).to_string(),
                version: "0.1.0".to_string(),
                target: TRIPLE.to_string(),
                url: String::new(),
                sha256: sha_of(bytes),
                size: bytes.len() as u64,
                local_path: Some((*name).to_string()),
            }
        })
        .collect()
}

fn target() -> Target {
    Target { host: "203.0.113.7".to_string(), port: 22, user: "root".to_string(), key_path: PathBuf::from("/keys/id"), known_hosts: PathBuf::from("/keys/known_hosts") }
}

/// A server that stages files, records what it was told, and can be made to fail.
struct Stager {
    runs: Mutex<Vec<String>>,
    copies: Mutex<Vec<(PathBuf, String)>>,
    fail_copy: bool,
    step_exit: i32,
    can_copy: bool,
}

impl Stager {
    fn new() -> Stager {
        Stager { runs: Mutex::new(Vec::new()), copies: Mutex::new(Vec::new()), fail_copy: false, step_exit: 0, can_copy: true }
    }

    fn runs(&self) -> Vec<String> {
        self.runs.lock().unwrap().clone()
    }

    fn copies(&self) -> Vec<(PathBuf, String)> {
        self.copies.lock().unwrap().clone()
    }
}

impl SshTransport for Stager {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Err(Words::new("azworkspace-ssh-unreachable"))
    }

    fn run(&self, _target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
        self.runs.lock().unwrap().push(script.to_string());
        if script.contains("mktemp -d /tmp/azlin-stage.") {
            return Ok(Output { code: 0, stdout: format!("AZ-STAGE={STAGE}\n"), ..Output::default() });
        }
        if script.starts_with("rm -rf -- ") {
            return Ok(Output::default());
        }
        if self.step_exit != 0 {
            return Ok(Output { code: self.step_exit, stderr: "AZ-ERROR=checksum:azdrive\n".to_string(), ..Output::default() });
        }
        let state = if script.contains("MODE=check") { "AZ-STATE=unchanged\n" } else { "AZ-STATE=changed\n" };
        Ok(Output { code: 0, stdout: state.to_string(), ..Output::default() })
    }

    fn copy_file(&self, target: &Target, local: &std::path::Path, remote: &str, _timeout: Duration) -> Outcome<()> {
        if !self.can_copy {
            return Err(Words::new("azworkspace-ssh-copy-unsupported"));
        }
        self.copies.lock().unwrap().push((local.to_path_buf(), remote.to_string()));
        if self.fail_copy {
            return Err(Words::new("azworkspace-ssh-copy-failed").arg("host", &target.host));
        }
        Ok(())
    }
}

#[test]
fn a_list_may_have_a_local_file_and_no_address_and_the_old_lists_are_still_read() {
    let dir = TempDir::new("deliver-local-json");
    let list = local_list(&dir);
    let text = serde_json::to_string(&list).unwrap();
    assert!(text.contains("local_path"));
    let back: Vec<ServerBinary> = serde_json::from_str(&text).unwrap();
    assert_eq!(back, list);
    // a list of published files has no local_path and writes none
    let old = r#"[{"name":"azdrive","version":"0.1.0","target":"x86_64-unknown-linux-musl","url":"https://example.org/azdrive","sha256":"2222222222222222222222222222222222222222222222222222222222222222","size":5}]"#;
    let parsed: Vec<ServerBinary> = serde_json::from_str(old).unwrap();
    assert_eq!(parsed[0].local_path, None);
    assert!(!serde_json::to_string(&parsed).unwrap().contains("local_path"));
}

#[test]
fn an_entry_needs_an_address_or_a_local_file_and_a_bad_one_names_its_field() {
    let dir = TempDir::new("deliver-local-check");
    let field = |entry: &ServerBinary| entry.check().unwrap_err().get("field").map(str::to_string);
    let mut entry = local_list(&dir).remove(0);
    assert!(entry.check().is_ok(), "a local file and no address");
    let mut nothing = entry.clone();
    nothing.local_path = None;
    assert_eq!(field(&nothing).as_deref(), Some("url"), "neither");
    entry.local_path = Some(String::new());
    assert_eq!(field(&entry).as_deref(), Some("local_path"));
    entry.local_path = Some("a\nb".to_string());
    assert_eq!(field(&entry).as_deref(), Some("local_path"));
    entry.local_path = Some("azlin-deliver".to_string());
    entry.url = "http://example.org/x".to_string();
    assert_eq!(field(&entry).as_deref(), Some("url"), "an address that is there is still checked");
    entry.url = "https://example.org/x".to_string();
    assert!(entry.check().is_ok(), "both set is fine: the local file wins");
}

#[test]
fn a_local_file_is_found_from_the_folder_of_the_list_and_must_have_the_size_and_the_hash() {
    let dir = TempDir::new("deliver-local-file");
    let list = local_list(&dir);
    let path = local_file(&list[0], dir.path()).unwrap();
    assert_eq!(path, dir.path().join("azlin-deliver"));
    // an absolute path is taken as it is
    let mut absolute = list[1].clone();
    absolute.local_path = Some(dir.path().join("azdrive").to_string_lossy().into_owned());
    assert!(local_file(&absolute, std::path::Path::new("/nowhere")).is_ok());

    let bad_field = |binary: &ServerBinary| local_file(binary, dir.path()).unwrap_err();
    let mut wrong_hash = list[0].clone();
    wrong_hash.sha256 = "0".repeat(64);
    let words = bad_field(&wrong_hash);
    assert_eq!((words.key.as_str(), words.get("field"), words.get("name")), ("azworkspace-deliver-binary-bad", Some("local_path"), Some("azlin-deliver")));
    let mut wrong_size = list[0].clone();
    wrong_size.size += 1;
    assert_eq!(bad_field(&wrong_size).get("field"), Some("local_path"));
    let mut missing = list[0].clone();
    missing.local_path = Some("nothing-here".to_string());
    assert_eq!(bad_field(&missing).get("field"), Some("local_path"));
    let mut none = list[0].clone();
    none.local_path = None;
    assert_eq!(bad_field(&none).get("field"), Some("local_path"));
    // one changed byte
    fs::write(dir.path().join("azdrive"), b"drive program, a bit longeR").unwrap();
    assert_eq!(bad_field(&list[1]).get("field"), Some("local_path"));
}

#[test]
fn the_script_installs_the_staged_copy_and_never_calls_a_download_for_it() {
    let dir = TempDir::new("deliver-local-script");
    let list = local_list(&dir);
    let staged = vec![("azlin-deliver".to_string(), format!("{STAGE}/azlin-deliver")), ("azdrive".to_string(), format!("{STAGE}/azdrive"))];
    let script = deliver_script_staged(&list, TRIPLE, Mode::Apply, &staged).unwrap().script;
    for entry in &list {
        let line = format!("want_program '{}' 'file:{STAGE}/{}' '{}'\n", entry.name, entry.name, entry.sha256);
        assert!(script.contains(&line), "{line}");
    }
    assert!(script.contains("file:*) cp \"${2#file:}\""), "the function copies the staged file");
    assert!(script.contains("file:*) ;;"), "no check for curl when the file is staged");
    // without the copies the script is not made
    assert_eq!(deliver_script_staged(&list, TRIPLE, Mode::Apply, &[]).unwrap_err().get("field"), Some("local_path"));
    // a staged path outside a stage folder is refused: it goes into a script
    let outside = vec![("azlin-deliver".to_string(), "/etc/passwd".to_string()), ("azdrive".to_string(), format!("{STAGE}/azdrive"))];
    assert_eq!(deliver_script_staged(&list, TRIPLE, Mode::Apply, &outside).unwrap_err().get("field"), Some("local_path"));
    let quote = vec![("azlin-deliver".to_string(), format!("{STAGE}/a'b")), ("azdrive".to_string(), format!("{STAGE}/azdrive"))];
    assert!(deliver_script_staged(&list, TRIPLE, Mode::Apply, &quote).is_err());
    // a look needs no file
    let look = deliver_script(&list, TRIPLE, Mode::Check).unwrap().script;
    assert!(look.contains("MODE=check") && look.contains("want_program 'azdrive' '' "), "{look}");
}

#[test]
fn only_a_file_in_a_stage_folder_is_a_stage_path() {
    assert!(stage_path_ok("/tmp/azlin-stage.Ab12Cd34/azdrive"));
    for bad in ["/tmp/azlin-stage.x/../etc/passwd", "/tmp/other/azdrive", "/tmp/azlin-stage.x/a b", "/tmp/azlin-stage.x/$(id)", "azlin-stage.x/azdrive", "/tmp/azlin-stage.x/a;b"] {
        assert!(!stage_path_ok(bad), "{bad}");
    }
}

#[test]
fn the_step_copies_both_files_installs_from_the_copies_and_removes_the_folder() {
    let dir = TempDir::new("deliver-local-run");
    let list = local_list(&dir);
    let server = Stager::new();
    let state = apply_deliver(&server, &target(), &list, TRIPLE, dir.path(), &Limits::default()).unwrap();
    assert_eq!(state, StepState::Changed);
    assert_eq!(
        server.copies(),
        vec![(dir.path().join("azlin-deliver"), format!("{STAGE}/azlin-deliver")), (dir.path().join("azdrive"), format!("{STAGE}/azdrive"))]
    );
    let runs = server.runs();
    assert_eq!(runs.len(), 3, "make the folder, run the step, remove the folder");
    assert!(runs[0].contains("chmod 0700"));
    assert!(runs[1].contains(&format!("file:{STAGE}/azdrive")));
    assert_eq!(runs[2], format!("rm -rf -- '{STAGE}'\n"));
}

#[test]
fn a_file_that_differs_is_refused_before_anything_is_sent() {
    let dir = TempDir::new("deliver-local-differs");
    let mut list = local_list(&dir);
    list[1].sha256 = "f".repeat(64);
    let server = Stager::new();
    let error = apply_deliver(&server, &target(), &list, TRIPLE, dir.path(), &Limits::default()).unwrap_err();
    assert_eq!((error.key.as_str(), error.get("field"), error.get("name")), ("azworkspace-deliver-binary-bad", Some("local_path"), Some("azdrive")));
    assert!(server.runs().is_empty(), "no command");
    assert!(server.copies().is_empty(), "no copy");
}

#[test]
fn the_folder_is_removed_when_a_copy_fails_and_when_the_step_fails() {
    let dir = TempDir::new("deliver-local-fail");
    let list = local_list(&dir);

    let mut copy_fails = Stager::new();
    copy_fails.fail_copy = true;
    let error = apply_deliver(&copy_fails, &target(), &list, TRIPLE, dir.path(), &Limits::default()).unwrap_err();
    assert_eq!(error.key, "azworkspace-ssh-copy-failed");
    let runs = copy_fails.runs();
    assert_eq!(runs.len(), 2, "the folder was made and removed, the step never ran");
    assert_eq!(runs[1], format!("rm -rf -- '{STAGE}'\n"));

    let mut step_fails = Stager::new();
    step_fails.step_exit = 21;
    let error = apply_deliver(&step_fails, &target(), &list, TRIPLE, dir.path(), &Limits::default()).unwrap_err();
    assert_eq!(error.key, "azworkspace-install-checksum", "{error}");
    let runs = step_fails.runs();
    assert_eq!(runs.last().unwrap(), &format!("rm -rf -- '{STAGE}'\n"));

    let mut cannot = Stager::new();
    cannot.can_copy = false;
    let error = apply_deliver(&cannot, &target(), &list, TRIPLE, dir.path(), &Limits::default()).unwrap_err();
    assert_eq!(error.key, "azworkspace-ssh-copy-unsupported");
    assert_eq!(cannot.runs().last().unwrap(), &format!("rm -rf -- '{STAGE}'\n"));
}

#[test]
fn a_list_of_published_files_makes_no_folder_and_no_copy() {
    let dir = TempDir::new("deliver-local-url");
    let list: Vec<ServerBinary> = local_list(&dir)
        .into_iter()
        .map(|mut b| {
            b.local_path = None;
            b.url = format!("https://example.org/{}", b.name);
            b
        })
        .collect();
    let server = Stager::new();
    assert_eq!(apply_deliver(&server, &target(), &list, TRIPLE, dir.path(), &Limits::default()).unwrap(), StepState::Changed);
    assert!(server.copies().is_empty());
    assert_eq!(server.runs().len(), 1);
    assert!(server.runs()[0].contains("'https://example.org/azdrive'"));
}

#[test]
fn when_both_are_set_the_local_file_wins() {
    let dir = TempDir::new("deliver-local-both");
    let mut list = local_list(&dir);
    for entry in &mut list {
        entry.url = format!("https://example.org/{}", entry.name);
    }
    let server = Stager::new();
    apply_deliver(&server, &target(), &list, TRIPLE, dir.path(), &Limits::default()).unwrap();
    assert_eq!(server.copies().len(), 2);
    let script = &server.runs()[1];
    assert!(script.contains(&format!("'file:{STAGE}/azdrive'")));
    assert!(!script.contains("want_program 'azdrive' 'https://"));
}

#[test]
fn a_look_copies_nothing_and_reads_the_state_the_server_prints() {
    let dir = TempDir::new("deliver-local-look");
    let list = local_list(&dir);
    let server = Stager::new();
    let report = check_deliver(&server, &target(), &list, TRIPLE, &Limits::default()).unwrap();
    assert_eq!(report.state, Some(CheckState::Unchanged));
    assert!(server.copies().is_empty());
    assert_eq!(server.runs().len(), 1);
}

#[cfg(unix)]
#[test]
fn on_a_real_shell_the_staged_file_is_installed_and_a_wrong_hash_ends_with_the_checksum_error() {
    use std::process::Command;
    // the script uses the tools of a Linux server; a computer without them (macOS) skips this test
    if Command::new("sha256sum").arg("--version").output().map_or(true, |o| !o.status.success()) {
        return;
    }
    let dir = TempDir::new("deliver-local-shell");
    let list = local_list(&dir);
    let staged_dir = dir.path().join("azlin-stage.test");
    fs::create_dir(&staged_dir).unwrap();
    fs::write(staged_dir.join("azdrive"), b"drive program, a bit longer").unwrap();
    let script = deliver_script_staged(
        &list,
        TRIPLE,
        Mode::Apply,
        &[("azlin-deliver".to_string(), format!("{STAGE}/azlin-deliver")), ("azdrive".to_string(), format!("{STAGE}/azdrive"))],
    )
    .unwrap()
    .script;
    // only the two functions that fetch and install, with the folders pointed at the test folder
    let start = script.find("fetch_program() {").unwrap();
    let end = script.find("want_unit() {").unwrap();
    let functions = script[start..end].replace("/usr/local/bin", &dir.path().join("bin").to_string_lossy()).replace(" -o root -g root", "");
    fs::create_dir(dir.path().join("bin")).unwrap();
    let run = |sha: &str| {
        let program = format!("set -eu\nSUDO=''\nMODE=apply\nCHANGED=0\nMISSING=0\nDRIFT=0\nTMP=$(mktemp -d)\n{functions}want_program azdrive 'file:{}/azdrive' '{sha}'\necho \"CHANGED=$CHANGED\"\n", staged_dir.display());
        Command::new("sh").arg("-c").arg(program).output().unwrap()
    };
    let good = run(&list[1].sha256);
    assert_eq!(good.status.code(), Some(0), "{}", String::from_utf8_lossy(&good.stderr));
    assert!(String::from_utf8_lossy(&good.stdout).contains("CHANGED=1"));
    assert_eq!(fs::read(dir.path().join("bin/azdrive")).unwrap(), b"drive program, a bit longer");
    // the same call with a hash that the file does not have: refused, and the old file stays
    fs::remove_file(dir.path().join("bin/azdrive")).unwrap();
    let bad = run(&"a".repeat(64));
    assert_eq!(bad.status.code(), Some(21));
    assert!(String::from_utf8_lossy(&bad.stderr).contains("AZ-ERROR=checksum:azdrive"));
    assert!(!dir.path().join("bin/azdrive").exists());
    // a staged file that is not there ends with its own error and not with a download
    let missing = Command::new("sh")
        .arg("-c")
        .arg(format!("set -eu\nSUDO=''\nMODE=apply\nCHANGED=0\nMISSING=0\nDRIFT=0\nTMP=$(mktemp -d)\n{functions}want_program azdrive 'file:{}/nothing' '{}'\n", staged_dir.display(), list[1].sha256))
        .output()
        .unwrap();
    assert_eq!(missing.status.code(), Some(22), "{}", String::from_utf8_lossy(&missing.stderr));
}

/// The list the programs publish, as it is checked in.
const CHECKED_IN_LIST: &str = include_str!("../../azlin-deliver/server-binaries.json");

#[test]
fn every_entry_of_the_checked_in_list_passes_the_check_of_the_app_and_installs_for_both_cpus() {
    let file: serde_json::Value = serde_json::from_str(CHECKED_IN_LIST).unwrap();
    let binaries: Vec<ServerBinary> = serde_json::from_value(file["binaries"].clone()).unwrap();
    assert_eq!(binaries.len(), 4, "two programs, two CPUs");
    for binary in &binaries {
        binary.check().unwrap_or_else(|e| panic!("{} {}: {e}", binary.name, binary.target));
    }
    for triple in ["x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl"] {
        for mode in [Mode::Check, Mode::Apply] {
            if file["published"] == true {
                deliver_script(&binaries, triple, mode).unwrap_or_else(|e| panic!("{triple}: {e}"));
            }
        }
    }
}
