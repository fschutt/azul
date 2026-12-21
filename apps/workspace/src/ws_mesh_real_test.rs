//! The runners through the folder of the mesh and the local network, against a folder of a test and a stand-in serving machine (a
//! thread that does what `azci mesh serve` does with a decision), and an announcer on this computer's loopback.

use std::{
    net::{Ipv4Addr, SocketAddr, UdpSocket},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

use azlin_mesh_requests::{write_private, Requests};
use azproxy::lan::{announce_on, Announcement, DiscoverSettings};
use azul_storage::testing::TempDir;
use azworkspace_core::mesh::{MeshBackend, MeshError};
use serde_json::json;

use super::AzciMesh;

const NOW: u64 = 1_800_000_000;

fn mirror(dir: &std::path::Path, handle: &str, name: &str) {
    let value = json!({"v": 1, "handle": handle, "name": name, "id": "00", "fp": "ab:cd", "code": "123456", "os": "linux", "arch": "x86_64",
        "azci": "0.1.0", "relayed_by": null, "founder": true, "founder_name": "pc", "asked": false, "expires": u64::MAX / 2, "served_by": "pc"});
    let requests = Requests::of_mesh(dir);
    write_private(&requests.file(handle, "json"), &serde_json::to_vec(&value).unwrap()).unwrap();
}

/// A serving machine that answers the first decision for `handle` with `answer`, and says what it was given.
fn serving(dir: &std::path::Path, handle: &'static str, answer: Result<String, String>) -> std::thread::JoinHandle<Option<(&'static str, String, String)>> {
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

#[test]
fn the_open_requests_are_read_from_the_folder_and_cleaned() {
    let dir = TempDir::new("mesh-real-requests");
    let mesh = AzciMesh::at(dir.path().to_path_buf(), Duration::from_millis(100), None);
    assert_eq!(mesh.requests(NOW), Ok(Vec::new()), "no folder yet: no request");
    mirror(dir.path(), "laptop", "lap\u{202e}top\u{7}");
    let requests = mesh.requests(NOW).unwrap();
    assert_eq!(requests.len(), 1);
    let one = &requests[0];
    assert_eq!((one.id.as_str(), one.code.as_str(), one.from.as_str(), one.can_accept), ("laptop", "123456", "pc", true));
    assert!(!one.name.contains('\u{202e}') && !one.name.contains('\u{7}'), "{:?}", one.name);
    assert_eq!(mesh.machines(), Err(MeshError::NotBuilt("azci")));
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
    assert!(matches!(mesh.ask("laptop"), Err(MeshError::Failed(_))));
    assert_eq!(server.join().unwrap().map(|d| (d.0, d.2)), Some(("ask", "123456".to_string())), "ask sends the code that is shown");
}

#[test]
fn a_decision_that_no_serving_machine_answers_is_unreachable() {
    let dir = TempDir::new("mesh-real-silent");
    let mesh = AzciMesh::at(dir.path().to_path_buf(), Duration::from_millis(100), None);
    mirror(dir.path(), "laptop", "laptop");
    assert_eq!(mesh.refuse("laptop"), Err(MeshError::Unreachable));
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
    assert_eq!((found[0].name.as_str(), found[0].address.as_str(), found[0].ssh_port, found[0].addable), ("pi", "127.0.0.1", Some(22), true));
}
