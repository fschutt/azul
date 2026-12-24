//! The runners through the folder of the mesh, `azci::install`, and the local network, against test folders, a stand-in
//! serving machine, a scripted SSH transport, and an announcer on this computer's loopback.

use std::{
    collections::VecDeque,
    net::{Ipv4Addr, SocketAddr, UdpSocket},
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use azci::mesh::net::{
    keys,
    members::{self, Member, Role},
    util::Home,
};
use azlin_mesh_requests::{write_private, Requests};
use azproxy::lan::{announce_on, Announcement, DiscoverSettings};
use azul_storage::testing::TempDir;
use azworkspace_core::{
    mesh::{MachineKind, MachineState, Machines, MeshBackend, MeshError, Removed, UpdateState},
    ssh::{self, HostKey, Output, SshTransport, Target},
    words::{Outcome, Words},
};
use serde_json::json;

use super::{machine_of, Asked, AzciMesh, Seen, ANSWER_SECS};

const NOW: u64 = 1_800_000_000;
const FP: &str = "SHA256:HIZtEQv3FVtQqcVb6wfrN+Z6jPBZCB3ypH9AcjZ0KtU";
const HOST_LINE: &str = "10.0.0.2 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIKRXV5SCpECPszp/IH5lbzyilMVsbssgYt9YU48KgmmD";

fn mirror(dir: &Path, handle: &str, name: &str) {
    let value = json!({"v": 1, "handle": handle, "name": name, "id": "00", "fp": "ab:cd", "code": "123456", "os": "linux", "arch": "x86_64",
        "azci": "0.1.0", "relayed_by": null, "founder": true, "founder_name": "pc", "asked": false, "expires": u64::MAX / 2, "served_by": "pc"});
    let requests = Requests::of_mesh(dir);
    write_private(&requests.file(handle, "json"), &serde_json::to_vec(&value).unwrap()).unwrap();
}

/// A serving machine that answers the first decision for `handle` with `answer`, and says what it was given.
fn serving(dir: &Path, handle: &'static str, answer: Result<String, String>) -> std::thread::JoinHandle<Option<(&'static str, String, String)>> {
    let requests = Requests::of_mesh(dir);
    std::thread::spawn(move || {
        for _ in 0..500 {
            if let Some(decision) = requests.take_decision(handle) {
                requests.write_result(handle, &answer).unwrap();
                return Some(decision);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        None
    })
}

struct ScriptedSsh {
    fp: String,
    answers: Mutex<VecDeque<Output>>,
}

impl ScriptedSsh {
    fn new(fp: &str, answers: Vec<Output>) -> ScriptedSsh {
        ScriptedSsh { fp: fp.to_string(), answers: Mutex::new(answers.into()) }
    }
}

impl SshTransport for ScriptedSsh {
    fn scan_host_key(&self, _host: &str, _port: u16) -> Outcome<HostKey> {
        Ok(HostKey { line: HOST_LINE.to_string(), algorithm: "ssh-ed25519".to_string(), fingerprint: self.fp.clone() })
    }

    fn run(&self, _target: &Target, script: &str, _timeout: Duration) -> Outcome<Output> {
        // no install before this one was left without its proof
        if script.contains("azci.unproven") && script.contains("[ -f") {
            return Ok(Output { code: 1, ..ok("") });
        }
        Ok(self.answers.lock().unwrap().pop_front().unwrap_or_else(|| panic!("unexpected script: {script}")))
    }

    fn copy_file(&self, _target: &Target, _local: &Path, _remote: &str, _timeout: Duration) -> Outcome<()> {
        Ok(())
    }
}

fn ok(stdout: &str) -> Output {
    Output { code: 0, stdout: stdout.to_string(), stderr: String::new(), truncated: false, ..Output::default() }
}

fn unhex(hex: &str) -> Vec<u8> {
    (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect()
}

fn write_signed_azci(dir: &Path) -> (String, String) {
    let signer = azci::cache_trust::Signing::generate().unwrap();
    let mut bytes = vec![0u8; 64];
    bytes[..4].copy_from_slice(b"\x7fELF");
    bytes[4] = 2;
    bytes[5] = 1;
    bytes[18..20].copy_from_slice(&0x3eu16.to_le_bytes());
    bytes.extend_from_slice(b"azci-mesh-update-test");
    let file = dir.join("azci-x86_64-unknown-linux-musl");
    std::fs::write(&file, &bytes).unwrap();
    let program = azci::update::Program::read(&file, &azci::replicate::sha384_of).unwrap();
    let text = azci::update_record::text_of(&program);
    let sig_hex = azci::cache_trust::sign_bytes(&signer, azci::cache_trust::DOMAIN_POOL, text.as_bytes()).unwrap();
    let (record, sig) = azci::update_record::files_of(&file);
    std::fs::write(record, text).unwrap();
    std::fs::write(sig, unhex(&sig_hex)).unwrap();
    (signer.public_hex(), program.sha384)
}

#[test]
fn the_open_requests_are_read_from_the_folder_and_cleaned() {
    let dir = TempDir::new("mesh-real-requests");
    let mesh = AzciMesh::at(dir.path().to_path_buf(), Duration::from_millis(100), None);
    assert_eq!(mesh.requests(NOW), Ok(Vec::new()), "no folder yet: no request");
    mirror(dir.path(), "laptop", "lap\u{202e}top\u{7}");
    let requests = mesh.requests(NOW).unwrap();
    assert_eq!(requests.len(), 1);
    let one = &requests[0];
    assert_eq!(one.asked_at, 0, "this azci did not say when it asked");
    assert_eq!(super::request_of(&json!({"handle": "a", "asked_at": NOW - 90, "expires": NOW}), NOW).asked_at, NOW - 90);
    assert_eq!(super::request_of(&json!({"handle": "a", "asked_at": NOW + 90, "expires": NOW}), NOW).asked_at, 0, "a time that has not come is none");
    assert_eq!((one.id.as_str(), one.code.as_str(), one.from.as_str(), one.can_accept), ("laptop", "123456", "pc", true));
    assert!(!one.name.contains('\u{202e}') && !one.name.contains('\u{7}'), "{:?}", one.name);
    assert_eq!(mesh.machines(), Ok(Machines::default()), "empty store and mesh return empty list without creating folders");
    assert!(!dir.path().join("store").exists());
}

#[test]
fn foreign_machine_fields_and_update_versions_are_sanitized() {
    let dirty = azci::install::MachineEntry {
        kind: azci::install::MachineKind::Mesh,
        id: "0f\u{202e}".to_string(),
        name: "box\u{202e}1".to_string(),
        login: "mesh\u{7}".to_string(),
        os: "lin\u{1b}[31mux".to_string(),
        arch: "x86\u{202e}_64".to_string(),
        version: Some("0.1\u{7}.0".to_string()),
        update: azci::install::MachineUpdate::Available("0.2\u{202e}.0\u{7}".to_string()),
        online: Some(true),
        jobs: Some(0),
        why: None,
        this_machine: false,
    };
    let cleaned = machine_of(&dirty, MachineState::Idle);
    assert_eq!(cleaned.id, dirty.id, "the id is sent back as it came, and never shown");
    for field in [&cleaned.name, &cleaned.login, &cleaned.os, &cleaned.arch] {
        assert!(!field.contains('\u{202e}') && !field.contains('\u{7}') && !field.contains('\u{1b}'), "{field:?}");
    }
    let version = cleaned.version.unwrap();
    assert!(!version.contains('\u{7}'), "{version:?}");
    match cleaned.update {
        UpdateState::Available(latest) => assert!(!latest.contains('\u{202e}') && !latest.contains('\u{7}'), "{latest:?}"),
        other => panic!("expected Available, got {other:?}"),
    }
}

#[test]
fn an_accept_with_the_code_goes_to_the_serving_machine_and_its_answer_comes_back() {
    let dir = TempDir::new("mesh-real-accept");
    let mesh = AzciMesh::at(dir.path().to_path_buf(), Duration::from_secs(5), None);
    mirror(dir.path(), "laptop", "laptop");
    assert_eq!(mesh.accept("laptop", "654321"), Err(MeshError::CodeDiffers));
    assert!(Requests::of_mesh(dir.path()).take_decision("laptop").is_none(), "nothing was written for another code");
    assert_eq!(mesh.accept("desktop", "123456"), Err(MeshError::Gone));
    let server = serving(dir.path(), "laptop", Ok("laptop is in".to_string()));
    assert_eq!(mesh.accept("laptop", "123 456"), Ok(()));
    assert_eq!(server.join().unwrap(), Some(("accept", "window".to_string(), "123456".to_string())));
    let server = serving(dir.path(), "laptop", Err("the owner key is not on this machine".to_string()));
    assert!(matches!(mesh.ask("laptop", "123 456"), Err(MeshError::Failed(_))));
    assert_eq!(server.join().unwrap().map(|d| (d.0, d.2)), Some(("ask", "123456".to_string())), "ask sends the code that is shown");
    // the request on the screen ended, and another machine asks under its name
    for refused in [mesh.ask("laptop", "111111"), mesh.refuse("laptop", "111111")] {
        assert_eq!(refused, Err(MeshError::CodeDiffers));
    }
    assert!(Requests::of_mesh(dir.path()).take_decision("laptop").is_none(), "no decision about a machine that nobody saw");
}

#[test]
fn a_decision_that_no_serving_machine_answers_is_unreachable() {
    let dir = TempDir::new("mesh-real-silent");
    let mesh = AzciMesh::at(dir.path().to_path_buf(), Duration::from_millis(100), None);
    mirror(dir.path(), "laptop", "laptop");
    assert_eq!(mesh.refuse("laptop", "123456"), Err(MeshError::Unreachable));
}

#[test]
fn update_and_remove_handle_ssh_and_mesh_machines() {
    let dir = TempDir::new("mesh-real-manage");
    let home_dir = dir.path().join("home");
    let store_root = dir.path().join("store");
    let exe_dir = dir.path().join("bin");
    std::fs::create_dir_all(store_root.join("nodes")).unwrap();
    std::fs::create_dir_all(&exe_dir).unwrap();
    let (release_hex, sha384) = write_signed_azci(&exe_dir);
    ssh::pin(&store_root.join("known_hosts"), &HostKey { line: HOST_LINE.to_string(), algorithm: "ssh-ed25519".to_string(), fingerprint: FP.to_string() }).unwrap();
    std::fs::write(store_root.join("nodes/vm"), "login=me@10.0.0.2\nport=22\nkey=store:k1\n").unwrap();

    // Mesh list with founder "pc" and member "worker".
    let home = Home::without_keyring(home_dir.clone());
    let founder = keys::Identity::generate().unwrap();
    let worker = keys::Identity::generate().unwrap();
    let owner = keys::create_owner(&home).unwrap();
    let (network, _) = members::found(&home, &owner, &founder, "pc", "office").unwrap();
    let (_, view) = network.add(&owner, &Member::of(&worker, "worker", Role::Member)).unwrap();
    let list = network.text().unwrap();

    let facts = "azci=0.1.0+g000000000001\ntarget=x86_64-unknown-linux-musl\nos=linux\narch=x86_64\nproto=3\n";
    let ssh = Arc::new(ScriptedSsh::new(FP, vec![ok(facts), ok("0\n"), ok(&format!("{sha384}  azci\n"))]));
    let mesh = AzciMesh::at(home_dir.clone(), Duration::from_millis(100), None)
        .with_store_ssh(store_root.clone(), ssh)
        .with_exe_dir(exe_dir.clone())
        .with_release_key(release_hex.clone());

    assert_eq!(mesh.update("vm", None), Ok(()));
    assert_eq!(mesh.update("worker", None), Err(MeshError::Refused(Words::new("azworkspace-mesh-update-pull-only").arg("name", "worker"))));
    assert_eq!(mesh.update("nobody", None), Err(MeshError::Refused(Words::new("azworkspace-mesh-no-machine").arg("name", "nobody"))));

    // Changed host key stops SSH update.
    let changed = Arc::new(ScriptedSsh::new("SHA256:changed", Vec::new()));
    let mesh_changed = AzciMesh::at(home_dir.clone(), Duration::from_millis(100), None)
        .with_store_ssh(store_root.clone(), changed)
        .with_exe_dir(exe_dir)
        .with_release_key(release_hex);
    assert_eq!(mesh_changed.update("vm", None), Err(MeshError::Refused(Words::new("azworkspace-mesh-host-key-changed").arg("host", "10.0.0.2"))));

    // Remove: founder refused, one of two with the same name, missing refused, ssh removed, mesh removed.
    assert_eq!(mesh.remove("pc", MachineKind::Member), Err(MeshError::Refused(Words::new("azworkspace-mesh-remove-founder").arg("name", "pc"))));
    std::fs::write(store_root.join("nodes/worker"), "login=me@10.0.0.3\nport=22\nkey=/k\n").unwrap();
    assert_eq!(mesh.remove("worker", MachineKind::Ssh), Ok(Removed::Everywhere), "the row of the SSH node");
    assert!(!store_root.join("nodes/worker").exists());
    assert_eq!(members::load(&home).unwrap().unwrap().1.members.len(), 2, "the member stays");
    assert_eq!(mesh.remove("nobody", MachineKind::Ssh), Err(MeshError::Refused(Words::new("azworkspace-mesh-no-machine").arg("name", "nobody"))));
    assert_eq!(mesh.remove("vm", MachineKind::Ssh), Ok(Removed::Everywhere));
    assert!(!store_root.join("nodes/vm").exists());
    assert_eq!(mesh.remove("worker", MachineKind::Member), Ok(Removed::Everywhere));

    // Missing owner key refuses mesh removal.
    let no_owner_dir = dir.path().join("no-owner");
    members::accept_first(&Home::without_keyring(no_owner_dir.clone()), "office", &view.owner, &list).unwrap();
    let mesh_no_owner = AzciMesh::at(no_owner_dir, Duration::from_millis(100), None);
    assert_eq!(mesh_no_owner.remove("worker", MachineKind::Member), Err(MeshError::Refused(Words::new("azworkspace-mesh-remove-owner-only").arg("name", "worker"))));
}

#[test]
fn a_node_of_the_command_line_is_updated_once_its_host_key_is_confirmed() {
    let dir = TempDir::new("mesh-real-host-key");
    let store_root = dir.path().join("store");
    let exe_dir = dir.path().join("bin");
    std::fs::create_dir_all(store_root.join("nodes")).unwrap();
    std::fs::create_dir_all(&exe_dir).unwrap();
    let (release_hex, sha384) = write_signed_azci(&exe_dir);
    std::fs::write(store_root.join("nodes/vm"), "login=me@10.0.0.2\nport=22\nkey=store:k1\n").unwrap();
    let facts = "azci=0.1.0+g000000000001\ntarget=x86_64-unknown-linux-musl\nos=linux\narch=x86_64\nproto=3\n";
    let ssh = Arc::new(ScriptedSsh::new(FP, vec![ok(facts), ok("0\n"), ok(&format!("{sha384}  azci\n"))]));
    let mesh = AzciMesh::at(dir.path().join("home"), Duration::from_millis(100), None)
        .with_store_ssh(store_root.clone(), ssh)
        .with_exe_dir(exe_dir)
        .with_release_key(release_hex);

    assert_eq!(mesh.update("vm", None), Err(MeshError::HostKey { host: "10.0.0.2".to_string(), fingerprint: FP.to_string() }));
    assert!(matches!(mesh.update("vm", Some("SHA256:other")), Err(MeshError::Failed(why)) if why.contains("Nothing was sent")), "the key changed under the question");
    assert!(!store_root.join("known_hosts").exists(), "nothing is pinned without the person");
    assert_eq!(mesh.update("vm", Some(FP)), Ok(()));
    assert!(std::fs::read_to_string(store_root.join("known_hosts")).unwrap().contains("ssh-ed25519"));
}

#[test]
fn a_damaged_member_list_is_said_beside_the_machines_that_can_be_read() {
    let dir = TempDir::new("mesh-real-damaged");
    let home_dir = dir.path().join("home");
    let store_root = dir.path().join("store");
    std::fs::create_dir_all(store_root.join("nodes")).unwrap();
    std::fs::write(store_root.join("nodes/vm"), "login=me@10.0.0.2\nport=22\nkey=/k\n").unwrap();
    let home = Home::without_keyring(home_dir.clone());
    let founder = keys::Identity::generate().unwrap();
    let owner = keys::create_owner(&home).unwrap();
    let _ = members::found(&home, &owner, &founder, "pc", "office").unwrap();
    let text = std::fs::read_to_string(home.members_file()).unwrap();
    // another name for the machine, and the signature no longer fits
    let damaged = text.replace("\nserver pc ", "\nserver pd ");
    assert_ne!(damaged, text);
    std::fs::write(home.members_file(), damaged).unwrap();

    let ssh = Arc::new(ScriptedSsh::new(FP, Vec::new()));
    let found = AzciMesh::at(home_dir, Duration::from_millis(100), None).with_store_ssh(store_root, ssh).machines().unwrap();
    assert_eq!(found.list.iter().map(|m| (m.name.as_str(), m.state.clone())).collect::<Vec<_>>(), [("vm", MachineState::Unasked)]);
    assert_eq!(found.missing.map(|words| words.key), Some("azworkspace-mesh-members-unread".to_string()));
}

#[test]
fn a_machine_that_announces_itself_is_found_on_the_local_network() {
    let socket = UdpSocket::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
    let address = socket.local_addr().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let me = Announcement { program: "azproxy".to_string(), name: "pi".to_string(), ssh_port: 22, port: 8080, version: "0.1.0".to_string() };
    let announcer = std::thread::spawn(move || announce_on(socket, false, 30, &me, &flag, &mut |_| {}));
    let settings = DiscoverSettings { targets: vec![address], bind: SocketAddr::from((Ipv4Addr::LOCALHOST, 0)), wait: Duration::from_millis(700) };
    let dir = TempDir::new("mesh-real-lan");
    let found = AzciMesh::at(dir.path().to_path_buf(), Duration::from_millis(100), Some(settings)).discover(5).unwrap();
    stop.store(true, Ordering::SeqCst);
    let _ = announcer.join();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!((found[0].name.as_str(), found[0].address.as_str(), found[0].ssh_port), ("pi", "127.0.0.1", 22));
}

#[test]
fn a_machine_is_not_asked_until_a_person_asks_and_silence_is_counted() {
    let dir = TempDir::new("mesh-real-asked");
    let store_root = dir.path().join("store");
    std::fs::create_dir_all(store_root.join("nodes")).unwrap();
    // two names that look the same once they are cut
    let names = [format!("{}-one", "b".repeat(60)), format!("{}-two", "b".repeat(60))];
    for name in &names {
        std::fs::write(store_root.join("nodes").join(name), "login=me@10.0.0.2\nport=22\nkey=store:k1\n").unwrap();
    }
    let facts = "azci=0.1.0+g000000000001\ntarget=x86_64-unknown-linux-musl\nproto=3\nAZ-RUNNING=1\n";
    let ssh = Arc::new(ScriptedSsh::new(FP, vec![ok(facts), ok(facts)]));
    let mesh = AzciMesh::at(dir.path().join("home"), Duration::from_millis(100), None).with_store_ssh(store_root.clone(), ssh);
    let list = mesh.machines().unwrap().list;
    assert_eq!(list.iter().map(|m| &m.state).collect::<Vec<_>>(), [&MachineState::Unasked, &MachineState::Unasked]);
    assert_eq!(list[0].name, list[1].name, "both are cut to the same");
    assert_eq!([&list[0].id, &list[1].id], [&names[0], &names[1]]);
    // the command line took the host key without a question: the person confirms it here once, and then the machine can be asked
    let unconfirmed = mesh.ask_machines().unwrap().list;
    assert_eq!(unconfirmed.iter().map(|m| &m.state).collect::<Vec<_>>(), [&MachineState::Unconfirmed, &MachineState::Unconfirmed]);
    assert_eq!(mesh.trust(&names[0], None), Err(MeshError::HostKey { host: "10.0.0.2".to_string(), fingerprint: FP.to_string() }));
    assert!(mesh.trust(&names[0], Some("SHA256:other")).is_err() && !store_root.join("known_hosts").exists());
    assert_eq!(mesh.trust(&names[0], Some(FP)), Ok(()));
    let asked = mesh.ask_machines().unwrap().list;
    assert_eq!(asked.iter().map(|m| &m.state).collect::<Vec<_>>(), [&MachineState::Running(1), &MachineState::Running(1)]);
    assert_eq!(mesh.remove(&asked[1].id, MachineKind::Ssh), Ok(Removed::Everywhere));
    assert_eq!(mesh.machines().unwrap().list.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), [names[0].as_str()]);

    let entry = |online: Option<bool>| azci::install::MachineEntry {
        kind: azci::install::MachineKind::Ssh,
        id: "a".to_string(),
        name: "a".to_string(),
        login: String::new(),
        os: String::new(),
        arch: String::new(),
        version: None,
        update: azci::install::MachineUpdate::Unknown,
        online,
        jobs: None,
        why: None,
        this_machine: false,
    };
    let mut seen = Seen::default();
    assert_eq!(seen.state_of(&entry(None), 1_000), MachineState::Unasked);
    seen.asked.insert("a".to_string(), (1_000, Asked::Answers(Some(0))));
    assert_eq!(seen.state_of(&entry(None), 1_100), MachineState::Idle);
    assert_eq!(seen.state_of(&entry(None), 1_000 + ANSWER_SECS), MachineState::Unasked, "an old answer says nothing about now");
    // a member of the network is looked at every time: its silence grows with each look
    assert_eq!(seen.state_of(&entry(Some(false)), 2_000), MachineState::Silent(0));
    assert_eq!(seen.state_of(&entry(Some(false)), 2_000 + 180), MachineState::Silent(3));
    assert_eq!(seen.state_of(&entry(Some(true)), 2_200), MachineState::Idle);
    assert_eq!(seen.state_of(&entry(Some(false)), 2_300), MachineState::Silent(0), "it answered in between");
    // an SSH machine is only as silent as it was when somebody asked
    let mut seen = Seen::default();
    seen.asked.insert("a".to_string(), (3_000, Asked::Silent));
    assert_eq!(seen.state_of(&entry(None), 3_000), MachineState::Silent(0));
    assert_eq!(seen.state_of(&entry(None), 3_500), MachineState::Silent(0), "nobody asked again");
    assert_eq!(seen.state_of(&entry(None), 9_000), MachineState::Unasked);
    seen.asked.insert("a".to_string(), (9_000, Asked::Silent));
    assert_eq!(seen.state_of(&entry(None), 9_000), MachineState::Silent(100), "silent at both questions");
    seen.asked.insert("a".to_string(), (9_100, Asked::Not(Words::new("azworkspace-ssh-auth-failed"))));
    assert_eq!(seen.state_of(&entry(None), 9_100), MachineState::Refused(Words::new("azworkspace-ssh-auth-failed")));
}

#[test]
fn a_new_release_shows_as_an_update_of_the_machine_that_has_an_older_one() {
    let dir = TempDir::new("mesh-real-release");
    let (store_root, base) = (dir.path().join("store"), dir.path().join("source"));
    std::fs::create_dir_all(store_root.join("nodes")).unwrap();
    std::fs::write(store_root.join("nodes/vm"), "login=me@10.0.0.2\nport=22\nkey=store:k1\n").unwrap();
    ssh::pin(&store_root.join("known_hosts"), &HostKey { line: HOST_LINE.to_string(), algorithm: "ssh-ed25519".to_string(), fingerprint: FP.to_string() }).unwrap();
    let signer = azci::cache_trust::Signing::generate().unwrap();
    let text = format!("azlin-install-manifest 2\nprogram azci\nversion 0.2.0+gbbbbbbbbbbbb\nserial 2\nissued {}\nfile x86_64-linux azci-x86_64-linux-x86-64-v2 {} 5 x86-64-v2\n", azproxy::clock::now(), "a".repeat(64));
    std::fs::create_dir_all(base.join("azci")).unwrap();
    std::fs::write(base.join("azci/manifest"), &text).unwrap();
    std::fs::write(base.join("azci/manifest.sig"), unhex(&azci::cache_trust::sign_bytes(&signer, azci::cache_trust::DOMAIN_POOL, text.as_bytes()).unwrap())).unwrap();
    let facts = "azci=0.1.0+g000000000001\ntarget=x86_64-unknown-linux-musl\nproto=3\nAZ-RUNNING=0\n";
    let mesh = AzciMesh::at(dir.path().join("home"), Duration::from_millis(100), None)
        .with_store_ssh(store_root, Arc::new(ScriptedSsh::new(FP, vec![ok(facts)])))
        .with_release_key(signer.public_hex())
        .with_source(&base);
    let first = mesh.machines().unwrap().list;
    assert_eq!((&first[0].update, &first[0].version), (&UpdateState::Unknown, &None), "it never said its version");
    let asked = mesh.ask_machines().unwrap().list;
    assert_eq!(asked[0].update, UpdateState::Available("0.2.0+gbbbbbbbbbbbb".to_string()));
    assert_eq!(asked[0].state, MachineState::Idle);
}
