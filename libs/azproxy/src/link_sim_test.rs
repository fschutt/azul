use azul_storage::{CallLimits, HttpCall, Method};

use super::*;

fn get(sim: &LinkSim, path: &str, headers: &[(&str, &str)]) -> HttpReply {
    let call = HttpCall {
        method: Method::Get,
        url: format!("https://sim.test{path}"),
        headers: headers.iter().map(|(name, value)| ((*name).to_string(), (*value).to_string())).collect(),
        body: Vec::new(),
        content_type: String::new(),
        limits: CallLimits::object(1024 * 1024),
    };
    sim.send(&call).unwrap()
}

#[test]
fn an_object_has_a_strong_etag_that_follows_its_content() {
    let sim = LinkSim::new();
    sim.put("abcdefghijkl", b"one");
    let first = get(&sim, "/l/abcdefghijkl", &[]);
    assert_eq!((first.status, first.body.as_slice()), (200, &b"one"[..]));
    let tag = first.header("etag").unwrap().to_string();
    assert!(tag.starts_with('"') && !tag.starts_with("W/"), "{tag}");
    assert_eq!(get(&sim, "/l/abcdefghijkl", &[]).header("etag"), Some(tag.as_str()));
    sim.put("abcdefghijkl", b"two");
    assert_ne!(get(&sim, "/l/abcdefghijkl", &[]).header("etag"), Some(tag.as_str()));
}

#[test]
fn a_matching_etag_is_304_and_a_failed_if_match_is_412() {
    let sim = LinkSim::new();
    sim.put("abcdefghijkl", b"one");
    let tag = get(&sim, "/l/abcdefghijkl", &[]).header("etag").unwrap().to_string();
    let not_modified = get(&sim, "/l/abcdefghijkl", &[("If-None-Match", &tag)]);
    assert_eq!((not_modified.status, not_modified.body.len()), (304, 0));
    assert_eq!(get(&sim, "/l/abcdefghijkl", &[("If-None-Match", "\"other\"")]).status, 200);
    assert_eq!(get(&sim, "/l/abcdefghijkl", &[("If-Match", &tag)]).status, 200);
    assert_eq!(get(&sim, "/l/abcdefghijkl", &[("If-Match", "\"other\"")]).status, 412);
}

#[test]
fn a_range_is_206_with_its_content_range_and_a_range_past_the_end_is_416() {
    let sim = LinkSim::new();
    sim.put("abcdefghijkl", b"0123456789");
    let part = get(&sim, "/l/abcdefghijkl", &[("Range", "bytes=2-4")]);
    assert_eq!((part.status, part.body.as_slice(), part.header("content-range")), (206, &b"234"[..], Some("bytes 2-4/10")));
    let tail = get(&sim, "/l/abcdefghijkl", &[("Range", "bytes=8-99")]);
    assert_eq!((tail.status, tail.body.as_slice(), tail.header("content-range")), (206, &b"89"[..], Some("bytes 8-9/10")));
    assert_eq!(get(&sim, "/l/abcdefghijkl", &[("Range", "bytes=10-12")]).status, 416);
}

#[test]
fn an_id_it_does_not_hold_and_a_path_that_is_not_a_link_are_404() {
    let sim = LinkSim::new();
    sim.put("abcdefghijkl", b"x");
    assert_eq!(get(&sim, "/l/zzzzzzzzzzzz", &[]).status, 404);
    assert_eq!(get(&sim, "/x/abcdefghijkl", &[]).status, 404);
    assert_eq!(get(&sim, "/l/", &[]).status, 404);
    sim.remove("abcdefghijkl");
    assert_eq!(get(&sim, "/l/abcdefghijkl", &[]).status, 404);
}

#[test]
fn the_faults_do_what_they_say() {
    let sim = LinkSim::new();
    sim.put("abcdefghijkl", b"0123456789");
    sim.fault("abcdefghijkl", Fault::Status(503));
    let busy = get(&sim, "/l/abcdefghijkl", &[]);
    assert_eq!((busy.status, busy.header("retry-after")), (503, Some("1")));
    sim.fault("abcdefghijkl", Fault::Redirect);
    let moved = get(&sim, "/l/abcdefghijkl", &[]);
    assert_eq!((moved.status, moved.header("location")), (302, Some("/elsewhere/abcdefghijkl")));
    sim.fault("abcdefghijkl", Fault::NoEtag);
    assert_eq!(get(&sim, "/l/abcdefghijkl", &[]).header("etag"), None);
    sim.fault("abcdefghijkl", Fault::WeakEtag);
    assert!(get(&sim, "/l/abcdefghijkl", &[]).header("etag").unwrap().starts_with("W/"));
    sim.fault("abcdefghijkl", Fault::IgnoreRange);
    let whole = get(&sim, "/l/abcdefghijkl", &[("Range", "bytes=0-2")]);
    assert_eq!((whole.status, whole.body.len()), (200, 10));
    sim.fault("abcdefghijkl", Fault::BadRange);
    assert_eq!(get(&sim, "/l/abcdefghijkl", &[("Range", "bytes=0-2")]).header("content-range"), Some("bytes 1-3/10"));
    sim.clear_fault("abcdefghijkl");
    assert_eq!(get(&sim, "/l/abcdefghijkl", &[]).status, 200);
}

#[test]
fn an_object_can_change_after_some_ranged_requests() {
    let sim = LinkSim::new();
    sim.put("abcdefghijkl", b"old old old");
    sim.change_after("abcdefghijkl", 1, b"new new new");
    let first = get(&sim, "/l/abcdefghijkl", &[("Range", "bytes=0-3")]);
    assert_eq!(first.body, b"old ");
    let second = get(&sim, "/l/abcdefghijkl", &[("Range", "bytes=4-7")]);
    assert_eq!(second.body, b"new ", "the content changed under the second request");
    assert_ne!(first.header("etag"), second.header("etag"));
}

#[test]
fn a_file_is_read_on_every_request() {
    let dir = azul_storage::testing::TempDir::new("azproxy-sim");
    let path = dir.path().join("object");
    std::fs::write(&path, b"first").unwrap();
    let sim = LinkSim::new();
    sim.put_file("abcdefghijkl", path.clone());
    assert_eq!(get(&sim, "/l/abcdefghijkl", &[]).body, b"first");
    std::fs::write(&path, b"second").unwrap();
    assert_eq!(get(&sim, "/l/abcdefghijkl", &[]).body, b"second");
    std::fs::remove_file(&path).unwrap();
    assert_eq!(get(&sim, "/l/abcdefghijkl", &[]).status, 404);
}

#[test]
fn every_request_is_written_down_with_its_conditions_and_its_status() {
    let sim = LinkSim::new();
    sim.put("abcdefghijkl", b"x");
    let tag = get(&sim, "/l/abcdefghijkl", &[("Range", "bytes=0-0")]).header("etag").unwrap().to_string();
    get(&sim, "/l/abcdefghijkl", &[("If-None-Match", &tag)]);
    let seen = sim.seen();
    assert_eq!(seen.len(), 2);
    assert_eq!((seen[0].status, seen[0].range.as_deref()), (206, Some("bytes=0-0")));
    assert_eq!((seen[1].status, seen[1].if_none_match.as_deref()), (304, Some(tag.as_str())));
    assert_eq!(sim.count(304), 1);
}

#[test]
fn the_answer_over_the_cap_of_the_call_is_refused_like_a_real_transport_does() {
    let sim = LinkSim::new();
    sim.put("abcdefghijkl", &vec![7u8; 2048]);
    sim.fault("abcdefghijkl", Fault::IgnoreRange);
    let call = HttpCall { method: Method::Get, url: "https://sim.test/l/abcdefghijkl".to_string(), headers: vec![("Range".to_string(), "bytes=0-9".to_string())], body: Vec::new(), content_type: String::new(), limits: CallLimits::object(1024) };
    assert!(sim.send(&call).unwrap_err().contains("bigger"));
}

#[test]
fn the_loopback_server_speaks_http_with_the_same_rules() {
    use azdrive_cli::transport::UreqTransport;
    let sim = LinkSim::new();
    sim.put("abcdefghijkl", b"0123456789");
    let server = HttpSim::start(&sim);
    let transport = UreqTransport::new();
    let call = |headers: Vec<(String, String)>| HttpCall { method: Method::Get, url: server.link("abcdefghijkl"), headers, body: Vec::new(), content_type: String::new(), limits: CallLimits::object(1024) };
    let part = transport.send(&call(vec![("Range".to_string(), "bytes=2-4".to_string())])).unwrap();
    assert_eq!((part.status, part.body.as_slice(), part.header("content-range")), (206, &b"234"[..], Some("bytes 2-4/10")));
    let tag = part.header("etag").unwrap().to_string();
    let same = transport.send(&call(vec![("If-None-Match".to_string(), tag)])).unwrap();
    assert_eq!((same.status, same.body.len()), (304, 0));
    sim.fault("abcdefghijkl", Fault::Redirect);
    assert_eq!(transport.send(&call(Vec::new())).unwrap().status, 302, "a redirect comes back as an answer and is not followed");
    sim.clear_fault("abcdefghijkl");
    sim.remove("abcdefghijkl");
    assert_eq!(transport.send(&call(Vec::new())).unwrap().status, 404);
}
