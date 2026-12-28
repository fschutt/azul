use std::{
    collections::VecDeque,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use azul_crypto::vectors::encode_hex;
use azworkspace_core::{
    ssh::{HostKey, Output, SshTransport, Target},
    words::Outcome as WordsOutcome,
};

use super::*;
use crate::{
    cache_trust::{self, Signing},
    scratch::Scratch,
    update::{Outcome as UpdateOutcome, Program},
};

const FP: &str = "SHA256:HIZtEQv3FVtQqcVb6wfrN+Z6jPBZCB3ypH9AcjZ0KtU";
const HOST_LINE: &str = "203.0.113.12 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIKRXV5SCpECPszp/IH5lbzyilMVsbssgYt9YU48KgmmD";

/// The home of a computer that is in no network.
fn no_network(dir: &Path) -> MeshHome {
    MeshHome::at(dir.join("mesh"))
}

fn scratch(name: &str) -> Scratch {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/azci-install-tests")
        .join(format!("{name}-{}-{}", std::process::id(), clock::now_ns()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    Scratch::new(dir)
}

fn elf_x86_64() -> Vec<u8> {
    let mut bytes = vec![0u8; 64];
    bytes[..4].copy_from_slice(b"\x7fELF");
    bytes[4] = 2;
    bytes[5] = 1;
    bytes[18..20].copy_from_slice(&0x3eu16.to_le_bytes());
    bytes.extend_from_slice(b"azci-x86_64-test-binary");
    bytes
}

fn elf_aarch64() -> Vec<u8> {
    let mut bytes = elf_x86_64();
    bytes[18..20].copy_from_slice(&0xb7u16.to_le_bytes());
    bytes
}

fn write_signed_binary(dir: &Path, name: &str, bytes: &[u8], signer: &Signing) -> (PathBuf, Program) {
    let file = dir.join(name);
    fs::write(&file, bytes).unwrap();
    let program = Program::read(&file, &replicate::sha384_of).unwrap();
    let text = update_record::text_of(&program);
    let sig = cache_trust::seal_pool_list(signer.signing_keys(), text.as_bytes()).unwrap();
    let (record_file, sig_file) = update_record::files_of(&file);
    fs::write(record_file, text).unwrap();
    fs::write(sig_file, sig).unwrap();
    (file, program)
}

fn key_hex(signer: &Signing) -> String {
    encode_hex(&signer.verify_keys().to_bytes())
}

fn host_key(fp: &str) -> HostKey {
    HostKey { line: HOST_LINE.to_string(), algorithm: "ssh-ed25519".to_string(), fingerprint: fp.to_string() }
}

fn ok(stdout: impl Into<String>) -> Output {
    Output { code: 0, stdout: stdout.into(), stderr: String::new(), truncated: false, ..Output::default() }
}

fn fail(code: i32, stderr: impl Into<String>) -> Output {
    Output { code, stdout: String::new(), stderr: stderr.into(), truncated: false, ..Output::default() }
}

#[derive(Default)]
struct State {
    runs: Vec<String>,
    copies: Vec<(PathBuf, String)>,
    targets: Vec<Target>,
    answers: VecDeque<WordsOutcome<Output>>,
    copy_result: Option<WordsOutcome<()>>,
    scan_result: Option<WordsOutcome<HostKey>>,
}

struct ScriptedSsh {
    state: Arc<Mutex<State>>,
}

impl ScriptedSsh {
    fn new(answers: Vec<WordsOutcome<Output>>) -> (ScriptedSsh, Arc<Mutex<State>>) {
        let state = Arc::new(Mutex::new(State {
            answers: answers.into(),
            scan_result: Some(Ok(host_key(FP))),
            ..State::default()
        }));
        (ScriptedSsh { state: Arc::clone(&state) }, state)
    }

    fn with_scan(scan: WordsOutcome<HostKey>) -> (ScriptedSsh, Arc<Mutex<State>>) {
        let state = Arc::new(Mutex::new(State { scan_result: Some(scan), ..State::default() }));
        (ScriptedSsh { state: Arc::clone(&state) }, state)
    }
}

impl SshTransport for ScriptedSsh {
    fn scan_host_key(&self, _host: &str, _port: u16) -> WordsOutcome<HostKey> {
        self.state.lock().unwrap().scan_result.clone().unwrap_or_else(|| Ok(host_key(FP)))
    }

    fn run(&self, target: &Target, script: &str, _timeout: Duration) -> WordsOutcome<Output> {
        let mut st = self.state.lock().unwrap();
        st.targets.push(target.clone());
        st.runs.push(script.to_string());
        let mut answer = st.answers.pop_front().unwrap_or_else(|| panic!("unexpected ssh.run: {script}"));
        // an update names its run, and the node says it back
        if let (Ok(out), Some(run)) = (&mut answer, script.split_whitespace().find(|word| word.starts_with("run-"))) {
            out.stdout = out.stdout.replace("RUN", run);
        }
        answer
    }

    fn copy_file(&self, target: &Target, local: &Path, remote: &str, _timeout: Duration) -> WordsOutcome<()> {
        let mut st = self.state.lock().unwrap();
        st.targets.push(target.clone());
        st.copies.push((local.to_path_buf(), remote.to_string()));
        st.copy_result.clone().unwrap_or(Ok(()))
    }
}

#[test]
fn host_key_mismatch_and_unconfirmed_stop_before_step_one() {
    let dir = scratch("host-key-mismatch");
    let store_root = dir.join("store");
    let release = Signing::generate().unwrap();
    let (bin, _) = write_signed_binary(&dir, "azci-x86_64-unknown-linux-musl", &elf_x86_64(), &release);
    let (ssh, state) = ScriptedSsh::with_scan(Ok(host_key(FP)));
    let args = InstallArgs {
        ssh: "root@203.0.113.12".to_string(),
        key: PathBuf::from("store:deploy-0011"),
        name: Some("runner1".to_string()),
        binary: Some(bin.clone()),
        host_key: Some("SHA256:other".to_string()),
        allow_classical_kex: false,
        release_key: Some(key_hex(&release)),
    };
    let mut steps = Vec::new();
    let err = run_in_process(&ssh, &store_root, &no_network(&dir), &args, None, &mut |_| true, &mut |e| {
        if let Event::Step { step, .. } = e {
            steps.push(*step);
        }
    })
    .unwrap_err();
    assert!(err.code.starts_with("host-key"), "{err:?}");
    assert_eq!(err.exit, EXIT_DENIED);
    assert!(steps.is_empty(), "{steps:?}");
    assert!(state.lock().unwrap().runs.is_empty());

    // ask returning false when host_key is None
    let args_ask = InstallArgs { host_key: None, ..args.clone() };
    let err = run_in_process(&ssh, &store_root, &no_network(&dir), &args_ask, None, &mut |_| false, &mut |e| {
        if let Event::Step { step, .. } = e {
            steps.push(*step);
        }
    })
    .unwrap_err();
    assert_eq!(err.code, "host-key-unconfirmed");
    assert!(steps.is_empty());

    // pre-pinned different key in known_hosts also refuses before step 1
    fs::create_dir_all(&store_root).unwrap();
    ssh::pin(&store_root.join("known_hosts"), &host_key(FP)).unwrap();
    let err = run_in_process(&ssh, &store_root, &no_network(&dir), &args, None, &mut |_| true, &mut |e| {
        if let Event::Step { step, .. } = e {
            steps.push(*step);
        }
    })
    .unwrap_err();
    assert_eq!(err.code, "host-key-mismatch");
    assert!(steps.is_empty());
}

#[test]
fn unreachable_server_returns_exit_75_before_step_one() {
    let dir = scratch("unreachable");
    let store_root = dir.join("store");
    let (ssh, _) = ScriptedSsh::with_scan(Err(Words::new("azworkspace-ssh-unreachable").arg("host", "203.0.113.12")));
    let args = InstallArgs {
        ssh: "root@203.0.113.12".to_string(),
        key: PathBuf::from("store:deploy-0011"),
        host_key: Some(FP.to_string()),
        ..InstallArgs::default()
    };
    let mut steps = Vec::new();
    let err = run_in_process(&ssh, &store_root, &no_network(&dir), &args, None, &mut |_| true, &mut |e| {
        if let Event::Step { step, .. } = e {
            steps.push(*step);
        }
    })
    .unwrap_err();
    assert_eq!(err.exit, EXIT_TRY_LATER);
    assert_eq!(err.code, "ssh-unreachable");
    assert!(steps.is_empty());
}

#[test]
fn store_key_validation_round_trip_and_cli_refusal() {
    let node = Node {
        name: "runner1".to_string(),
        login: "root@203.0.113.12".to_string(),
        port: 2222,
        key: PathBuf::from("store:deploy-0011"),
        control: None,
        pins: None,
        kex: Default::default(),
    };
    let text = node.to_text();
    assert!(text.contains("key=store:deploy-0011\n"), "{text}");
    assert_eq!(Node::parse("runner1", &text), Some(node.clone()));
    assert_eq!(Node::parse("runner1", "login=root@203.0.113.12\nport=22\nkey=store:\n"), None);
    assert_eq!(Node::parse("runner1", "login=root@203.0.113.12\nport=22\nkey=store:../bad\n"), None);

    // CLI helpers refuse store: nodes cleanly.
    assert!(node::forward(&node, &["status".to_string()]).unwrap_err().contains("key store"));
    assert!(node::facts(&node).is_none());
    assert!(node::health(&node).is_none());

    let dir = scratch("bad-store-key");
    let (ssh, _) = ScriptedSsh::with_scan(Ok(host_key(FP)));
    let bad = InstallArgs {
        ssh: "root@203.0.113.12".to_string(),
        key: PathBuf::from("store:../escape"),
        host_key: Some(FP.to_string()),
        ..InstallArgs::default()
    };
    let err = run_in_process(&ssh, &dir.join("store"), &no_network(&dir), &bad, None, &mut |_| true, &mut |_| {}).unwrap_err();
    assert_eq!(err.exit, EXIT_USAGE);
}

#[test]
fn wrong_release_signature_and_missing_key_are_refused() {
    let dir = scratch("wrong-sig");
    let store_root = dir.join("store");
    let real = Signing::generate().unwrap();
    let other = Signing::generate().unwrap();
    let (bin, _) = write_signed_binary(&dir, "azci-x86_64-unknown-linux-musl", &elf_x86_64(), &other);
    let (ssh, _) = ScriptedSsh::new(vec![Ok(ok("Linux x86_64\n"))]);
    let args = InstallArgs {
        ssh: "root@203.0.113.12".to_string(),
        key: PathBuf::from("store:deploy-0011"),
        binary: Some(bin),
        host_key: Some(FP.to_string()),
        release_key: Some(key_hex(&real)),
        ..InstallArgs::default()
    };
    let err = run_in_process(&ssh, &store_root, &no_network(&dir), &args, None, &mut |_| true, &mut |_| {}).unwrap_err();
    assert_eq!(err.code, "release-record");
    assert_eq!(err.exit, EXIT_REFUSED);
}

#[test]
fn wrong_os_or_arch_is_refused() {
    let dir = scratch("wrong-arch");
    let store_root = dir.join("store");
    let release = Signing::generate().unwrap();
    let (bin, _) = write_signed_binary(&dir, "azci-aarch64-unknown-linux-musl", &elf_aarch64(), &release);

    // Unsupported OS
    let (ssh, _) = ScriptedSsh::new(vec![Ok(ok("FreeBSD x86_64\n"))]);
    let args = InstallArgs {
        ssh: "root@203.0.113.12".to_string(),
        key: PathBuf::from("store:deploy-0011"),
        binary: Some(bin.clone()),
        host_key: Some(FP.to_string()),
        release_key: Some(key_hex(&release)),
        ..InstallArgs::default()
    };
    assert_eq!(run_in_process(&ssh, &store_root, &no_network(&dir), &args, None, &mut |_| true, &mut |_| {}).unwrap_err().code, "unsupported-machine");

    // Wrong CPU binary
    let (ssh, _) = ScriptedSsh::new(vec![Ok(ok("Linux x86_64\n"))]);
    assert_eq!(run_in_process(&ssh, &store_root, &no_network(&dir), &args, None, &mut |_| true, &mut |_| {}).unwrap_err().code, "wrong-cpu");
}

#[test]
fn happy_path_four_steps_wasmer_present_and_setup_fallback() {
    let dir = scratch("happy");
    let store_root = dir.join("store");
    let release = Signing::generate().unwrap();
    let (bin, _) = write_signed_binary(&dir, "azci-x86_64-unknown-linux-musl", &elf_x86_64(), &release);
    let facts = "azci=0.1.0+g0123456789ab\ntarget=x86_64-unknown-linux-musl\nos=linux\narch=x86_64\nproto=3\nkvm=yes\n";
    let (ssh, state) = ScriptedSsh::new(vec![
        Ok(ok("Linux x86_64\n")),
        Ok(ok("")), // mkdir stage
        Ok(ok("AZ-STATE=changed\n")),
        Ok(ok("yes\n")), // __has-wasmer
        Ok(ok("hello from AzCI\n")), // smoke
        Ok(ok(facts)), // __facts
    ]);
    let args = InstallArgs {
        ssh: "root@203.0.113.12:2222".to_string(),
        key: PathBuf::from("store:deploy-0011"),
        name: Some("box1".to_string()),
        binary: Some(bin.clone()),
        host_key: Some(FP.to_string()),
        allow_classical_kex: false,
        release_key: Some(key_hex(&release)),
    };
    let mut steps = Vec::new();
    let installed = run_in_process(&ssh, &store_root, &no_network(&dir), &args, None, &mut |seen| seen.fingerprint == FP, &mut |e| {
        if let Event::Step { step, .. } = e {
            steps.push(*step);
        }
    })
    .unwrap();
    assert_eq!(steps, vec![1, 2, 3, 4]);
    assert_eq!(installed.name, "box1");
    assert_eq!(installed.login, "root@203.0.113.12");
    assert_eq!(installed.ssh_port, 2222);
    assert_eq!(installed.version, "azci 0.1.0+g0123456789ab");
    assert!(installed.changed);
    assert!(matches!(installed.joined, Err(NotJoined::NoNetwork(_))), "{:?}", installed.joined);

    let st = state.lock().unwrap();
    assert_eq!(st.copies.len(), 1);
    assert_eq!(st.copies[0].0, bin);
    assert!(st.copies[0].1.starts_with("/tmp/azlin-stage.azci-") && st.copies[0].1.ends_with("/azci"), "{:?}", st.copies[0].1);
    assert!(!st.runs.iter().any(|r| r.contains("__setup")), "wasmer already present");
    assert!(st.runs.iter().any(|r| r.contains("tar -C \"$SMOKE\"")), "smoke uses remote tar");
    assert!(st.runs.iter().any(|r| r.contains("__receive") && r.contains("--own-base")), "no sender brings the base of the smoke job");
    drop(st);

    let saved = fs::read_to_string(store_root.join("nodes/box1")).unwrap();
    let parsed = Node::parse("box1", &saved).unwrap();
    assert_eq!(parsed.key, PathBuf::from("store:deploy-0011"));
    assert_eq!(parsed.port, 2222);
    assert!(store_root.join("known_hosts").is_file());
    let seen = update::load_seen(&Store { root: store_root.clone() }).unwrap();
    assert_eq!(seen.get("box1").unwrap().reported.azci, "0.1.0+g0123456789ab");

    // Second run with Wasmer missing calls __setup.
    let (ssh2, state2) = ScriptedSsh::new(vec![
        Ok(ok("Linux x86_64\n")),
        Ok(ok("")), // mkdir stage
        Ok(ok("AZ-STATE=unchanged\n")),
        Ok(ok("")), // __has-wasmer -> missing
        Ok(ok("Wasmer ready\n")), // __setup
        Ok(ok("hello from AzCI\n")), // smoke
        Ok(ok(facts)), // __facts
    ]);
    let installed2 = run_in_process(&ssh2, &store_root, &no_network(&dir), &args, None, &mut |_| true, &mut |_| {}).unwrap();
    assert!(!installed2.changed);
    assert!(state2.lock().unwrap().runs.iter().any(|r| r.contains("__setup")));
}

#[test]
fn a_classical_key_exchange_is_refused_before_the_program_is_sent() {
    let dir = scratch("classical-kex");
    let store_root = dir.join("store");
    let release = Signing::generate().unwrap();
    let (bin, _) = write_signed_binary(&dir, "azci-x86_64-unknown-linux-musl", &elf_x86_64(), &release);
    let classical = |stdout: &str| Output { kex: Some("curve25519-sha256".to_string()), ..ok(stdout) };
    let (ssh, state) = ScriptedSsh::new(vec![Ok(classical("Linux x86_64\n"))]);
    let args = InstallArgs {
        ssh: "root@203.0.113.12".to_string(),
        key: PathBuf::from("store:deploy-0011"),
        name: Some("box1".to_string()),
        binary: Some(bin),
        host_key: Some(FP.to_string()),
        allow_classical_kex: false,
        release_key: Some(key_hex(&release)),
    };
    let why = run_in_process(&ssh, &store_root, &no_network(&dir), &args, None, &mut |_| true, &mut |_| {}).unwrap_err();
    assert_eq!(why.code, "ssh-kex", "{}", why.message);
    assert!(why.message.contains("curve25519-sha256") && why.message.contains("--allow-classical-kex"), "{}", why.message);
    assert!(state.lock().unwrap().copies.is_empty());
    assert!(!store_root.join("nodes/box1").exists());

    // an update of a node that is there already, and of one that may use a classical exchange
    fs::create_dir_all(store_root.join("nodes")).unwrap();
    let store = Store { root: store_root.clone() };
    let facts = "azci=0.1.0+g000000000001\ntarget=x86_64-unknown-linux-musl\nos=linux\narch=x86_64\nproto=3\n";
    let programs = |_: &str, _: &str| Err("asked for a program".to_string());
    for (line, said) in [("", "no post-quantum key exchange"), ("kex=classical\n", "asked for a program")] {
        fs::write(store_root.join("nodes/box1"), format!("login=root@203.0.113.12\nport=22\nkey=store:deploy-0011\n{line}")).unwrap();
        let (ssh, _) = ScriptedSsh::new(vec![Ok(classical(facts))]);
        let fleet = TransportFleet::new(&ssh, &store, store_root.join("known_hosts"));
        let UpdateOutcome::Failed(why) = update::update_node(&fleet, "box1", &programs, false) else { panic!("{line:?}") };
        assert!(why.contains(said), "{line:?}: {why}");
    }
}

#[test]
fn tampered_local_wasmer_blob_is_not_staged() {
    let dir = scratch("tampered-wasmer");
    let store_root = dir.join("store");
    let digest = pinned_wasmer_digest("x86_64-unknown-linux-gnu").expect("linux x86_64 pin in tools.json");
    let blobs = store_root.join("tools/blobs");
    fs::create_dir_all(&blobs).unwrap();
    fs::write(blobs.join(digest.replace(':', "-")), b"tampered").unwrap();
    assert!(local_pinned_wasmer(&store_root, "linux", "x86_64").is_none());
}

#[test]
fn transport_fleet_covers_current_updated_busy_bad_sha_and_smoke_rollback() {
    let dir = scratch("fleet");
    let store_root = dir.join("store");
    fs::create_dir_all(store_root.join("nodes")).unwrap();
    let node_text = "login=root@203.0.113.12\nport=22\nkey=store:deploy-0011\n";
    fs::write(store_root.join("nodes/box1"), node_text).unwrap();
    let store = Store { root: store_root.clone() };
    let known_hosts = store_root.join("known_hosts");
    let release = Signing::generate().unwrap();
    let (_, program) = write_signed_binary(&dir, "azci-x86_64-unknown-linux-musl", &elf_x86_64(), &release);
    let facts = "azci=0.1.0+g000000000001\ntarget=x86_64-unknown-linux-musl\nos=linux\narch=x86_64\nproto=3\n";
    let facts_after = "azci=0.1.0+g000000000002\ntarget=x86_64-unknown-linux-musl\ncpu=x86-64-v3\nos=linux\narch=x86_64\nproto=3\n";
    let other_sha = "11".repeat(48);

    let programs = |_os: &str, _arch: &str| Ok(program.clone());

    // 1. Current
    let (ssh, _) = ScriptedSsh::new(vec![
        Ok(ok(facts)),
        Ok(ok("0\n")),
        Ok(ok(format!("{}  azci\n", program.sha384))),
        Ok(fail(1, "")), // no unfinished install
    ]);
    let fleet = TransportFleet::new(&ssh, &store, known_hosts.clone());
    assert!(matches!(update::update_node(&fleet, "box1", &programs, false), UpdateOutcome::Current(_)));

    // 1b. the program is there and never passed its smoke job, which fails: the kept one goes back
    let (ssh, state) = ScriptedSsh::new(vec![
        Ok(ok(facts)),
        Ok(ok("0\n")),
        Ok(ok(format!("{}  azci\n", program.sha384))),
        Ok(ok("")),
        Ok(fail(1, "boom")), // smoke
        Ok(ok("")), // restore
    ]);
    let fleet = TransportFleet::new(&ssh, &store, known_hosts.clone());
    let outcome = update::update_node(&fleet, "box1", &programs, false);
    assert!(matches!(outcome, UpdateOutcome::Failed(ref msg) if msg.contains("old program is back")), "{outcome:?}");
    assert!(state.lock().unwrap().runs.last().unwrap().contains("mv -f azci.prev azci"));

    // 2. Updated
    let (ssh, state) = ScriptedSsh::new(vec![
        Ok(ok(facts)),
        Ok(ok("0\n")),
        Ok(ok(format!("{other_sha}  azci\n"))),
        Ok(ok("")), // mkdir stage
        Ok(ok(format!("{}  azci.new\n", program.sha384))),
        Ok(ok("0\n")), // running again
        Ok(ok("")), // store_check
        Ok(ok(r#"{"run":"RUN","end":"done"}"#)),
        Ok(ok("")), // the mark of the install goes
        Ok(ok(facts_after)),
    ]);
    let fleet = TransportFleet::new(&ssh, &store, known_hosts.clone());
    assert!(matches!(update::update_node(&fleet, "box1", &programs, false), UpdateOutcome::Updated(_)));
    assert_eq!(state.lock().unwrap().copies.len(), 1);

    // 3. Busy
    let (ssh, _) = ScriptedSsh::new(vec![Ok(ok(facts)), Ok(ok("2\n"))]);
    let fleet = TransportFleet::new(&ssh, &store, known_hosts.clone());
    assert!(matches!(update::update_node(&fleet, "box1", &programs, false), UpdateOutcome::Refused(_)));

    // 4. Bad sha384
    let (ssh, state) = ScriptedSsh::new(vec![
        Ok(ok(facts)),
        Ok(ok("0\n")),
        Ok(ok(format!("{other_sha}  azci\n"))),
        Ok(ok("")), // mkdir stage
        Ok(ok(format!("{other_sha}  azci.new\n"))), // mismatch
        Ok(ok("")), // discard
    ]);
    let fleet = TransportFleet::new(&ssh, &store, known_hosts.clone());
    let outcome = update::update_node(&fleet, "box1", &programs, false);
    assert!(matches!(outcome, UpdateOutcome::Failed(ref msg) if msg.contains("sha384")), "{outcome:?}");
    assert!(state.lock().unwrap().runs.iter().any(|r| r.contains("rm -f")));

    // 5. The new program is bad
    let (ssh, state) = ScriptedSsh::new(vec![
        Ok(ok(facts)),
        Ok(ok("0\n")),
        Ok(ok(format!("{other_sha}  azci\n"))),
        Ok(ok("")), // mkdir stage
        Ok(ok(format!("{}  azci.new\n", program.sha384))),
        Ok(ok("0\n")), // running again
        Ok(ok("")), // store_check
        Ok(ok(r#"{"run":"RUN","end":"went-back","why":"job: boom"}"#)),
    ]);
    let fleet = TransportFleet::new(&ssh, &store, known_hosts);
    let outcome = update::update_node(&fleet, "box1", &programs, false);
    assert!(matches!(outcome, UpdateOutcome::WentBack(ref why) if why.contains("boom")), "{outcome:?}");
    assert!(state.lock().unwrap().runs.last().unwrap().contains("__take-new"));
}

/// The mesh folder `dir` of a machine without a keyring.
#[cfg(feature = "mesh")]
fn mesh_home(dir: &Path) -> MeshHome {
    MeshHome::without_keyring(dir.to_path_buf())
}

#[cfg(not(feature = "mesh"))]
fn mesh_home(dir: &Path) -> std::path::PathBuf {
    dir.to_path_buf()
}

#[test]
fn list_machines_empty_creates_nothing_and_lists_ssh_fixtures() {
    let dir = scratch("list");
    let store_root = dir.join("missing-store");
    let home_dir = dir.join("missing-home");
    let home = mesh_home(&home_dir);
    let empty = list_machines(&store_root, None, None, &home);
    assert!(empty.machines.is_empty());
    assert!(empty.mesh_error.is_none());
    assert!(!store_root.exists());
    assert!(!home_dir.exists());

    fs::create_dir_all(store_root.join("nodes")).unwrap();
    fs::write(store_root.join("nodes/vm"), "login=me@10.0.0.2\nport=5022\nkey=store:k1\n").unwrap();
    fs::write(store_root.join("nodes/broken"), "port=1\n").unwrap();
    let store = Store { root: store_root.clone() };
    update::record(&store, &[("vm".to_string(), "azci=0.1.0+gabcdef012345\ntarget=x86_64-unknown-linux-musl\nproto=3\n".to_string())], clock::now_ms());
    let listed = list_machines(&store_root, None, None, &home);
    assert_eq!(listed.machines.len(), 2);
    assert_eq!(listed.machines[0].name, "broken");
    assert_eq!(listed.machines[0].online, Some(false));
    assert_eq!(listed.machines[1].name, "vm");
    assert_eq!(listed.machines[1].kind, MachineKind::Ssh);
    assert_eq!(listed.machines[1].update, MachineUpdate::Unknown, "no release was seen here: not the build of this program decides");
    assert_eq!(listed.machines[1].login, "me@10.0.0.2:5022");
    assert_eq!(listed.machines[1].os, "linux");
    assert_eq!(listed.machines[1].arch, "x86_64");
    assert_eq!(listed.machines[1].version.as_deref(), Some("0.1.0+gabcdef012345"));
    assert_eq!(listed.machines[1].online, None);
    assert!(!home_dir.exists(), "no mesh key or folder created when empty");
}

#[test]
fn remove_machine_ssh_missing_and_invalid() {
    let dir = scratch("remove-ssh");
    let store_root = dir.join("store");
    let home = mesh_home(&dir.join("home"));
    fs::create_dir_all(store_root.join("nodes")).unwrap();
    fs::create_dir_all(store_root.join("node-status")).unwrap();
    fs::write(store_root.join("nodes/vm"), "login=me@10.0.0.2\nport=22\nkey=/k\n").unwrap();
    fs::write(store_root.join("node-status/vm"), "1\tunreachable\n").unwrap();

    assert!(matches!(remove_machine(&store_root, &home, "../vm", None), Err(RemoveError::NotFound(_))));
    assert!(matches!(remove_machine(&store_root, &home, "nobody", None), Err(RemoveError::NotFound(_))));
    assert_eq!(remove_machine(&store_root, &home, "vm", None), Ok(RemoveOutcome::Ssh { name: "vm".to_string() }));
    assert!(!store_root.join("nodes/vm").exists());
    assert!(!store_root.join("node-status/vm").exists());
}

#[cfg(feature = "mesh")]
#[test]
fn remove_machine_mesh_ambiguous_founder_no_owner_and_member() {
    use crate::mesh::net::{
        keys,
        members::{self, Member, Role},
        util::Home,
    };

    let dir = scratch("remove-mesh");
    let store_root = dir.join("store");
    let home_dir = dir.join("home");
    let home = Home::at(home_dir.clone());
    fs::create_dir_all(store_root.join("nodes")).unwrap();

    let founder = keys::Identity::generate().unwrap();
    let worker = keys::Identity::generate().unwrap();
    let owner = keys::create_owner(&home).unwrap();
    let (network, _) = members::found(&home, &owner, &founder, "pc", "office").unwrap();
    let _ = network.add(&owner, &Member::of(&worker, "worker", Role::Member)).unwrap();
    let now = |home: &Home| members::load(home).unwrap().unwrap().1;

    // Ambiguous when name exists in both SSH and mesh.
    fs::write(store_root.join("nodes/worker"), "login=me@10.0.0.2\nport=22\nkey=/k\n").unwrap();
    assert!(matches!(remove_machine(&store_root, &home, "worker", None), Err(RemoveError::Ambiguous(_))));
    assert!(store_root.join("nodes/worker").exists());
    // A kind says which one: the other one stays.
    assert_eq!(remove_machine(&store_root, &home, "worker", Some(MachineKind::Ssh)), Ok(RemoveOutcome::Ssh { name: "worker".to_string() }));
    assert!(!store_root.join("nodes/worker").exists());
    assert_eq!(now(&home).members.len(), 2);
    assert!(matches!(remove_machine(&store_root, &home, "worker", Some(MachineKind::Ssh)), Err(RemoveError::NotFound(_))));

    // The id names the member too, whatever another machine is called.
    let id = now(&home).named("pc").unwrap().id_text();
    assert!(matches!(remove_machine(&store_root, &home, &id, Some(MachineKind::Mesh)), Err(RemoveError::Refused(_))));

    // Founder cannot be removed.
    assert!(matches!(remove_machine(&store_root, &home, "pc", None), Err(RemoveError::Refused(_))));

    // Missing owner key refuses cleanly.
    let no_owner_dir = dir.join("no-owner");
    let no_owner = Home::at(no_owner_dir);
    let _ = members::accept_first(&no_owner, "office", &owner.verify, &network.text().unwrap()).unwrap();
    assert!(matches!(remove_machine(&store_root, &no_owner, "worker", None), Err(RemoveError::Refused(_))));
    assert!(!no_owner.key_file().exists(), "refusal must not create node.key");

    // Mesh-only removal removes member and commits higher epoch without creating node.key.
    let outcome = remove_machine(&store_root, &home, "worker", None).unwrap();
    assert_eq!(outcome, RemoveOutcome::Mesh { name: "worker".to_string(), epoch: 3, not_yet_at: Vec::new() });
    let after = now(&home);
    assert_eq!((after.members.len(), after.serial), (1, 3));
    assert!(!home.key_file().exists(), "no node.key created when only founder remains");
}

fn install_args(bin: &Path, release: &Signing) -> InstallArgs {
    InstallArgs {
        ssh: "root@203.0.113.12:2222".to_string(),
        key: PathBuf::from("store:deploy-0011"),
        name: Some("box1".to_string()),
        binary: Some(bin.to_path_buf()),
        host_key: Some(FP.to_string()),
        allow_classical_kex: false,
        release_key: Some(key_hex(release)),
    }
}

#[test]
fn an_install_over_a_working_node_puts_the_old_program_back_when_the_new_one_fails() {
    let dir = scratch("reinstall");
    let store_root = dir.join("store");
    let release = Signing::generate().unwrap();
    let (bin, _) = write_signed_binary(&dir, "azci-x86_64-unknown-linux-musl", &elf_x86_64(), &release);
    let args = install_args(&bin, &release);
    let run = |answers: Vec<WordsOutcome<Output>>| {
        let (ssh, state) = ScriptedSsh::new(answers);
        let failed = run_in_process(&ssh, &store_root, &no_network(&dir), &args, None, &mut |_| true, &mut |_| {}).unwrap_err();
        let runs = state.lock().unwrap().runs.clone();
        (failed, runs)
    };
    let replaced = || Ok(ok("AZ-PREV=yes\nAZ-STATE=changed\n"));

    // the smoke job fails
    let (failed, runs) = run(vec![Ok(ok("Linux x86_64\n")), Ok(ok("")), replaced(), Ok(ok("yes\n")), Ok(fail(44, "AZ-ERROR=smoke")), Ok(ok(""))]);
    assert_eq!(failed.code, "smoke");
    assert!(failed.message.ends_with("; the old program is back"), "{}", failed.message);
    assert!(runs.last().unwrap().contains("mv -f azci.prev azci"), "{runs:?}");
    let script = runs.iter().find(|r| r.contains("AZ-STATE=changed")).unwrap();
    let (check, keep, swap) = (script.find("__store-check").unwrap(), script.find("ln -f").unwrap(), script.find("mv -f").unwrap());
    assert!(check < keep && keep < swap, "{script}");

    // Wasmer does not start, and the old program cannot be put back: both are said
    let (failed, _) = run(vec![Ok(ok("Linux x86_64\n")), Ok(ok("")), replaced(), Ok(ok("")), Ok(fail(1, "no space left")), Ok(fail(1, "read-only"))]);
    assert!(failed.message.contains("no space left") && failed.message.contains("could not be put back: exit 1: read-only"), "{}", failed.message);

    // a first install has nothing to put back
    let (failed, runs) = run(vec![Ok(ok("Linux x86_64\n")), Ok(ok("")), Ok(ok("AZ-STATE=changed\n")), Ok(ok("yes\n")), Ok(fail(44, "AZ-ERROR=smoke"))]);
    assert!(!failed.message.contains("old program"), "{}", failed.message);
    assert!(!runs.iter().any(|r| r.contains("mv -f azci.prev azci")), "{runs:?}");

    // the new program refuses the folders of the node: nothing was replaced
    let (failed, _) = run(vec![Ok(ok("Linux x86_64\n")), Ok(ok("")), Ok(fail(42, "chmod 700 ~/.azlin\nAZ-ERROR=store-check"))]);
    assert_eq!(failed.code, "store-check");
    assert!(failed.message.contains("chmod 700 ~/.azlin") && failed.message.contains("stays in place"), "{}", failed.message);
    assert!(!store_root.join("nodes/box1").exists());
}

/// The real script in a home of its own, with small shell scripts as the programs.
#[cfg(unix)]
#[test]
fn an_install_that_lost_its_answer_keeps_the_program_that_worked() {
    use std::os::unix::fs::PermissionsExt;
    let home = scratch("script-home");
    let bin = home.join(".local/bin");
    fs::create_dir_all(&bin).unwrap();
    let program = |text: &str| format!("#!/bin/sh\n# {text}\nexit 0\n");
    let run = |script: &str| {
        let out = std::process::Command::new("sh").arg("-c").arg(script).env("HOME", &*home).output().unwrap();
        (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr))
    };
    let install = |text: &str| {
        let stage = home.join("stage");
        fs::create_dir_all(&stage).unwrap();
        fs::write(stage.join("azci"), program(text)).unwrap();
        let sha = replicate::sha384_of(&stage.join("azci")).unwrap();
        run(&install_binary_script(stage.to_str().unwrap(), sha.trim_start_matches("sha384:")))
    };
    let there = |name: &str| fs::read_to_string(bin.join(name)).unwrap_or_default();

    // the first install has nothing to keep
    let (good, said) = install("one");
    assert!(good && said.contains("AZ-STATE=changed") && !said.contains("AZ-PREV"), "{said}");
    assert!(run(&update::proven_script()).0 && !bin.join("azci.unproven").exists());
    // the second one keeps the first; its answer is lost, so nobody ends it
    let (good, said) = install("two");
    assert!(good && said.contains("AZ-PREV=yes"), "{said}");
    assert_eq!((there("azci"), there("azci.prev")), (program("two"), program("one")));
    // the same again says that there is something to go back to, and so does a third program: it does not take the place of the first
    let (good, said) = install("two");
    assert!(good && said.contains("AZ-PREV=yes") && said.contains("AZ-STATE=unchanged"), "{said}");
    let (good, said) = install("three");
    assert!(good && said.contains("AZ-PREV=yes"), "{said}");
    assert_eq!((there("azci"), there("azci.prev")), (program("three"), program("one")));
    assert!(run(&update::restore_script()).0);
    assert_eq!((there("azci"), bin.join("azci.unproven").exists()), (program("one"), false));
    // a program that passed its smoke job is the one to keep
    install("four");
    assert!(run(&update::proven_script()).0);
    install("five");
    assert_eq!((there("azci"), there("azci.prev")), (program("five"), program("four")));
    assert_eq!(fs::metadata(bin.join("azci")).unwrap().permissions().mode() & 0o111, 0o111);
    // a new program that refuses the folders replaces nothing
    let stage = home.join("stage");
    fs::create_dir_all(&stage).unwrap();
    fs::write(stage.join("azci"), "#!/bin/sh\necho chmod 700 x\nexit 1\n").unwrap();
    let sha = replicate::sha384_of(&stage.join("azci")).unwrap();
    let (good, said) = run(&install_binary_script(stage.to_str().unwrap(), sha.trim_start_matches("sha384:")));
    assert!(!good && said.contains("chmod 700 x") && said.contains("AZ-ERROR=store-check"), "{said}");
    assert_eq!((there("azci"), bin.join("azci.new").exists()), (program("five"), false));
}

#[test]
fn a_connection_that_drops_after_the_copy_takes_the_stage_folder_away() {
    let dir = scratch("dropped");
    let store_root = dir.join("store");
    let release = Signing::generate().unwrap();
    let (bin, _) = write_signed_binary(&dir, "azci-x86_64-unknown-linux-musl", &elf_x86_64(), &release);
    let (ssh, state) = ScriptedSsh::new(vec![
        Ok(ok("Linux x86_64\n")),
        Ok(ok("")), // mkdir stage
        Err(Words::new("azworkspace-ssh-unreachable").arg("host", "203.0.113.12")),
        Ok(ok("")), // rm -rf stage
    ]);
    assert!(run_in_process(&ssh, &store_root, &no_network(&dir), &install_args(&bin, &release), None, &mut |_| true, &mut |_| {}).is_err());
    let last = state.lock().unwrap().runs.last().cloned().unwrap();
    assert!(last.starts_with("rm -rf ") && last.contains("/tmp/azlin-stage.azci-"), "{last}");
}

#[test]
fn a_machine_with_a_long_name_is_listed_and_removed_by_its_whole_name() {
    let dir = scratch("long-names");
    let (store_root, home) = (dir.join("store"), mesh_home(&dir.join("home")));
    fs::create_dir_all(store_root.join("nodes")).unwrap();
    // 41, 48 and 64 characters, and two that are the same after 40; the longest are from an azci that had no limit
    let names = ["a".repeat(41), format!("{}-one", "b".repeat(44)), format!("{}-two", "b".repeat(44)), "c".repeat(64)];
    for name in &names {
        fs::write(store_root.join("nodes").join(name), "login=me@10.0.0.2\nport=22\nkey=/k\n").unwrap();
    }
    let ids = |store_root: &Path| list_machines(store_root, None, None, &home).machines.into_iter().map(|m| m.id).collect::<Vec<_>>();
    assert_eq!(ids(&store_root), names);
    assert_eq!(remove_machine(&store_root, &home, &names[2], Some(MachineKind::Ssh)), Ok(RemoveOutcome::Ssh { name: names[2].clone() }));
    assert_eq!(ids(&store_root), [names[0].clone(), names[1].clone(), names[3].clone()], "its neighbour stays");
    // a new machine gets no name that the network would cut
    assert_eq!(node::new_name(&names[1]), Ok(()));
    assert!(node::new_name(&"d".repeat(49)).unwrap_err().contains("at most 48"));
    assert!(node::new_name("-x").is_err() && node::new_name("").is_err());
}

#[test]
fn the_line_that_the_window_shows_is_one_that_azci_takes() {
    use azworkspace_core::installs::{InstallPlan, Program};
    let plan = InstallPlan {
        program: Program::Azci,
        server: "s1".to_string(),
        server_name: "Box".to_string(),
        name: "box".to_string(),
        login: "me@box.example".to_string(),
        ssh_port: 2222,
        key_file: Some("/home/me/a key".to_string()),
        key_store: None,
        host_key: FP.to_string(),
        update: false,
    };
    let line = plan.command();
    // read by a shell, as it stands
    let said = std::process::Command::new("sh").arg("-c").arg(format!("azci() {{ printf '%s\\n' \"$@\"; }}; {line}")).output().unwrap();
    let words: Vec<String> = String::from_utf8(said.stdout).unwrap().lines().map(str::to_string).collect();
    assert_eq!((words[0].as_str(), words[1].as_str()), ("install", "--ssh"), "{line}");
    let args = node::AddArgs::parse(&words[2..]).unwrap();
    assert_eq!(args.target, "me@box.example:2222");
    assert_eq!((args.key.as_deref(), args.name.as_deref(), args.host_key.as_deref()), (Some("/home/me/a key"), Some("box"), Some(FP)));
}

#[test]
fn root_runs_its_own_copy_of_the_program_and_only_after_the_digest() {
    let script = box_script("azci", &"a".repeat(96));
    let runs: Vec<&str> = script.lines().filter(|line| line.contains("native box")).collect();
    assert_eq!(runs, [r#"SUDO_USER="$ACCOUNT" SUDO_UID="$USER_ID" "$OWN/azci" native box --for "$PROGRAM" </dev/null"#]);
    let at = |text: &str| script.find(text).unwrap_or_else(|| panic!("{text} is missing"));
    assert!(at("cp \"$PROGRAM\"") < at("\"$GOT\" != \"$WANT\"") && at("\"$GOT\" != \"$WANT\"") < at("native box"));
}
