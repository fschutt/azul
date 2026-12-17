use super::*;
use crate::scratch::Scratch;

use std::{
    io::{Read, Write},
    net::TcpListener,
};

use crate::{
    bundled::Bundled,
    replicate::{open_kept, ToolSource},
};

const ADDRESS: &str = "https://store.example.test:8443/v1/blobs/sha384-abc";

#[test]
fn an_address_that_could_end_a_line_or_holds_a_password_is_refused() {
    assert!(checked(ADDRESS).is_ok());
    for bad in [
        "https://store.example.test/a\nheader = \"X: y\"",
        "https://store.example.test/a b",
        "https://store.example.test/a\"b",
        "https://store.example.test/a\\b",
        "https://store.example.test/a\rb",
    ] {
        let why = checked(bad).unwrap_err();
        assert!(why.contains("no space, quote, backslash or control character"), "{why}");
    }
    let why = checked("https://user:secret@store.example.test/v1").unwrap_err();
    assert!(why.contains("no user name or password"), "{why}");
    assert!(!why.contains("secret") && !why.contains("store.example.test"), "{why}");
}

#[test]
fn a_message_names_a_file_of_the_store_and_not_its_address() {
    let said = "curl: (6) Could not resolve host: store.example.test";
    let text = hidden(said, ADDRESS);
    assert_eq!(text, "curl: (6) Could not resolve host: the tool store");
    let text = hidden("curl: (7) Failed to connect to store.example.test port 8443: refused", ADDRESS);
    assert!(!text.contains("store.example.test"), "{text}");
    let text = hidden(&format!("{ADDRESS} gave nothing"), ADDRESS);
    assert_eq!(text, "the tool store gave nothing");
    assert_eq!(file_of(ADDRESS), "sha384-abc");
    assert_eq!(file_of("https://store.example.test/"), "a file");
    // an address with no host or no port is no reason to cut a message to pieces
    assert_eq!(hidden("a text", "not an address"), "a text");
    assert_eq!(hidden("a text", "http://:80/x"), "a text");
}

#[test]
fn a_store_that_does_not_answer_is_named_without_its_address() {
    // nothing listens on port 1
    let why = fetch("http://127.0.0.1:1/v1/index.json", None).unwrap_err();
    assert!(why.starts_with("the tool store (index.json): "), "{why}");
    assert!(!why.contains("127.0.0.1") && !why.contains("/v1"), "{why}");
    let why = fetch("http://example.test/v1/index.json", None).unwrap_err();
    assert_eq!(why, "the address of a web store starts with https://");
}

#[test]
fn another_host_with_the_start_of_this_machine_is_no_web_store() {
    for bad in [
        "http://127.0.0.1:80@evil.example/v1/index.json",
        "http://localhost:80@evil.example/v1/index.json",
        "http://localhost.evil.example/v1/index.json",
        "http://127.0.0.1:80x/v1/index.json",
    ] {
        assert_eq!(fetch(bad, None).unwrap_err(), "the address of a web store starts with https://", "{bad}");
    }
}

/// One request of the server below: its path, the `If-None-Match` it held and the status it got.
type Seen = (String, Option<String>, u16);

/// A server on this machine for `files.len()` requests, each on a connection of its own. The n-th request meets the file as it is then:
/// the tag (none: the store sends no `ETag`) and the bytes. A request that holds the tag of the file is answered 304.
fn serve(files: Vec<(Option<&'static str>, &'static str)>) -> (String, thread::JoinHandle<Vec<Seen>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let handle = thread::spawn(move || {
        let mut seen = Vec::new();
        for (tag, body) in files {
            let (mut stream, _) = listener.accept().unwrap();
            let mut text = String::new();
            while !text.contains("\r\n\r\n") {
                let mut buffer = [0u8; 4096];
                let n = stream.read(&mut buffer).unwrap();
                assert!(n > 0, "the request ended before its head did");
                text.push_str(&String::from_utf8_lossy(&buffer[..n]));
            }
            let path = text.split_whitespace().nth(1).unwrap_or("").to_string();
            let held = text.lines().find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("if-none-match").then(|| value.trim().to_string())
            });
            let (status, answer) = if tag.is_some() && held.as_deref() == tag {
                (304, format!("HTTP/1.1 304 Not Modified\r\nETag: {}\r\nConnection: close\r\n\r\n", tag.unwrap()))
            } else {
                let etag = tag.map(|tag| format!("ETag: {tag}\r\n")).unwrap_or_default();
                (200, format!("HTTP/1.1 200 OK\r\n{etag}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()))
            };
            stream.write_all(answer.as_bytes()).unwrap();
            seen.push((path, held, status));
        }
        seen
    });
    (base, handle)
}

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-location-{name}-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    Scratch::new(folder)
}

#[test]
fn a_file_that_is_kept_is_asked_with_its_tag_and_a_current_copy_is_not_sent_again() {
    let here = folder("kept");
    let keep = here.join("master-index");
    let (base, server) = serve(vec![(Some("\"v1\""), "one"), (Some("\"v1\""), "one"), (Some("\"v2\""), "two"), (Some("\"v2\""), "two")]);
    let url = format!("{base}/v1/index.json");
    let got: Vec<Vec<u8>> = (0..4).map(|_| fetch_kept(&url, &keep).unwrap()).collect();
    assert_eq!(got, [b"one".to_vec(), b"one".to_vec(), b"two".to_vec(), b"two".to_vec()]);
    let seen = server.join().unwrap();
    let held: Vec<Option<&str>> = seen.iter().map(|(_, held, _)| held.as_deref()).collect();
    assert_eq!(held, [None, Some("\"v1\""), Some("\"v1\""), Some("\"v2\"")], "each request holds the tag of the copy before it");
    let statuses: Vec<u16> = seen.iter().map(|(_, _, status)| *status).collect();
    assert_eq!(statuses, [200, 304, 200, 304], "a current copy is answered with no bytes, a changed file with the new bytes");
    assert!(seen.iter().all(|(path, _, _)| path == "/v1/index.json"));
    fs::remove_dir_all(&here).unwrap();
}

#[test]
fn a_copy_of_another_address_is_not_taken_for_this_one() {
    let here = folder("other");
    let keep = here.join("master-index");
    let (base, server) = serve(vec![(Some("\"a\""), "from a"), (Some("\"a\""), "from b")]);
    assert_eq!(fetch_kept(&format!("{base}/v1/a.json"), &keep).unwrap(), b"from a");
    assert_eq!(fetch_kept(&format!("{base}/v1/b.json"), &keep).unwrap(), b"from b");
    let seen = server.join().unwrap();
    assert_eq!(seen[1].1, None, "the tag of another address is not sent");
    assert_eq!(seen[1].2, 200);
    fs::remove_dir_all(&here).unwrap();
}

#[test]
fn a_store_that_sends_no_tag_is_asked_for_the_whole_file_each_time() {
    let here = folder("untagged");
    let keep = here.join("master-index");
    let (base, server) = serve(vec![(None, "x"), (None, "y")]);
    let url = format!("{base}/v1/index.json");
    assert_eq!(fetch_kept(&url, &keep).unwrap(), b"x");
    assert!(!keep.exists(), "a file with no tag has no kept copy");
    assert_eq!(fetch_kept(&url, &keep).unwrap(), b"y");
    let seen = server.join().unwrap();
    assert!(seen.iter().all(|(_, held, status)| held.is_none() && *status == 200));
    fs::remove_dir_all(&here).unwrap();
}

#[test]
fn a_damaged_kept_copy_is_asked_for_again() {
    let here = folder("damaged");
    let keep = here.join("master-index");
    fs::write(&keep, b"half a file").unwrap();
    let (base, server) = serve(vec![(Some("\"v1\""), "whole")]);
    assert_eq!(fetch_kept(&format!("{base}/v1/index.json"), &keep).unwrap(), b"whole");
    assert_eq!(server.join().unwrap()[0].1, None);
    assert!(kept_copy(&keep, &format!("{base}/v1/index.json")).is_some_and(|(tag, body)| tag == "\"v1\"" && body == b"whole"));
    fs::remove_dir_all(&here).unwrap();
}

#[test]
fn the_index_of_a_web_master_is_kept_between_runs() {
    let here = folder("web");
    let keep = here.join("master-index");
    let index = r#"{"format":1,"tools":[],"tables":{}}"#;
    let (base, server) = serve(vec![(Some("\"i1\""), index), (Some("\"i1\""), index)]);
    let master = Location::Web(format!("{base}/v1"));
    for run in 0..2 {
        // every run opens the store again, as a new process does: no index of the last run is in memory
        let store = open_kept(&master, &Bundled, here.join("scratch"), Some(keep.clone()));
        assert!(store.tools().unwrap().is_empty(), "run {run}");
    }
    let seen = server.join().unwrap();
    assert_eq!(seen.iter().map(|(path, _, _)| path.as_str()).collect::<Vec<_>>(), ["/v1/index.json", "/v1/index.json"]);
    assert_eq!(seen.iter().map(|(_, held, status)| (held.as_deref(), *status)).collect::<Vec<_>>(), [(None, 200), (Some("\"i1\""), 304)]);
    fs::remove_dir_all(&here).unwrap();
}
