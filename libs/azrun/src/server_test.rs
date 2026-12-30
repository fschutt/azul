use std::{io::Write, time::Duration};

use super::*;
use crate::{
    client,
    limits::Limits,
    plan::Announce,
    testkit::{live, running, test_limits, version_dir, Running, Scratch},
};

fn visitor(running: &Running, method: &str, target: &str, headers: &[(&str, &str)], body: &[u8]) -> client::Reply {
    let mut all = vec![("X-Azrun-Site", "blog.test"), (crate::network::HEADER, running.network.as_str()), (crate::bridge::PAUSE, "30")];
    all.extend_from_slice(headers);
    client::call(&running.socket, method, target, &all, body, Duration::from_secs(30)).unwrap()
}

/// The socket itself has a limit too, and it ended a pause after `read-seconds` of the runner.
#[test]
fn a_read_of_the_socket_lasts_as_long_as_the_body_may_pause() {
    let (socket, _proxy) = UnixStream::pair().unwrap();
    let of = |headers: &[(&str, &str)]| http::Request { method: "POST".to_string(), target: "/".to_string(), version: "HTTP/1.1".to_string(), headers: headers.iter().map(|(name, value)| ((*name).to_string(), (*value).to_string())).collect() };
    for (said, seconds) in [("60", 60), ("300", 300), ("0", 1)] {
        socket.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        wait_for_body(&socket, &of(&[(crate::bridge::PAUSE, said)]));
        assert_eq!(socket.read_timeout().unwrap(), Some(Duration::from_secs(seconds)));
    }
    socket.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    wait_for_body(&socket, &of(&[]));
    assert_eq!(socket.read_timeout().unwrap(), Some(Duration::from_secs(30)), "a request without a body keeps the limit of its head");
}

#[test]
fn a_visitor_request_goes_through_the_socket_to_the_app_and_back() {
    let running = running(test_limits());
    live(&running, 1, "memory_mb = 64");
    let reply = visitor(&running, "GET", "/echo?a=1", &[("Host", "blog.test"), ("X-Forwarded-Proto", "https")], b"");
    assert_eq!(reply.status, 200);
    assert!(reply.text().contains("X-Forwarded-Proto: https"), "{}", reply.text());
    let reply = visitor(&running, "POST", "/echo", &[("Content-Type", "text/plain")], b"posted text");
    assert!(reply.text().ends_with("\n\nposted text"), "{}", reply.text());
    let reply = visitor(&running, "GET", "/headers", &[], b"");
    assert_eq!(reply.header("X-Kept"), Some("yes"));
    assert_eq!(reply.headers.iter().filter(|(name, _)| name == "Set-Cookie").count(), 2);
    assert_eq!(reply.header("Server"), None);
}

#[test]
fn the_calls_work_over_the_socket_and_the_state_names_the_live_version() {
    let running = running(test_limits());
    live(&running, 1, "memory_mb = 64");
    let state = client::get(&running.socket, &running.network, "/v1/state").unwrap().json().unwrap();
    assert_eq!(state["sites"]["blog.test"]["live"], 1);
    let logs = client::get(&running.socket, &running.network, "/v1/logs?site=blog.test&lines=50").unwrap();
    assert!(logs.text().contains("v1 is live"), "{}", logs.text());
    let missing = client::get(&running.socket, &running.network, "/v1/unknown").unwrap();
    assert_eq!(missing.status, 404);
    assert!(missing.json().unwrap()["error"].as_str().unwrap().contains("is no call"));
}

#[test]
fn a_refusal_reaches_the_caller_although_the_body_was_not_read() {
    let running = running(test_limits());
    let big = vec![b'x'; 600 * 1024];
    let reply = client::call(&running.socket, "POST", "/v1/unknown", &[(crate::network::HEADER, running.network.as_str())], &big, Duration::from_secs(30)).unwrap();
    assert_eq!(reply.status, 404, "{}", reply.text());
    let reply = visitor(&running, "POST", "/echo", &[], &big);
    assert_eq!(reply.status, 503, "no version is announced yet: {}", reply.text());
    assert_eq!(reply.header("Retry-After"), Some("5"));
}

#[test]
fn a_head_that_is_no_http_or_too_long_is_answered_and_the_connection_ends() {
    let running = running(Limits { head_bytes: 1024, ..test_limits() });
    for (bytes, status) in [(b"nonsense\r\n\r\n".to_vec(), "400"), (format!("GET /{} HTTP/1.1\r\n\r\n", "a".repeat(3000)).into_bytes(), "431")] {
        let mut stream = UnixStream::connect(&running.socket).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        stream.write_all(&bytes).unwrap();
        let mut text = String::new();
        let _ = std::io::Read::read_to_string(&mut stream, &mut text);
        assert!(text.starts_with(&format!("HTTP/1.1 {status} ")), "{text}");
    }
}

#[test]
fn a_runner_full_of_visitors_refuses_the_next_with_its_mark_and_still_answers_the_proxy() {
    let running = running(Limits { connections: 1, read_seconds: 5, ..test_limits() });
    let _idle = UnixStream::connect(&running.socket).unwrap();
    thread::sleep(Duration::from_millis(200));
    let visitor = || client::call(&running.socket, "GET", "/", &[("X-Azrun-Site", "blog.test"), (crate::network::HEADER, running.network.as_str())], &[], Duration::from_secs(10)).unwrap();
    let refused = visitor();
    assert_eq!((refused.status, refused.header("Retry-After"), refused.header(crate::forward::REFUSAL_HEADER)), (503, Some("5"), Some("not-known")), "the mark says that another server may be asked");
    assert!(refused.text().contains("as many connections"), "{}", refused.text());
    assert_eq!(client::get_of_all(&running.socket, "/v1/health").unwrap().status, 200, "a call has a place of its own");
    // The places for calls have an end too.
    let more: Vec<UnixStream> = (0..CALLS).map(|_| UnixStream::connect(&running.socket).unwrap()).collect();
    thread::sleep(Duration::from_millis(300));
    assert_eq!(client::get_of_all(&running.socket, "/v1/health").unwrap().status, 503);
    drop((_idle, more));
    let until = std::time::Instant::now() + Duration::from_secs(10);
    while client::get_of_all(&running.socket, "/v1/health").unwrap().status != 200 {
        assert!(std::time::Instant::now() < until, "the places are not free again");
        thread::sleep(Duration::from_millis(50));
    }
    // The place of the visitor is free when the server has seen that he hung up.
    let until = std::time::Instant::now() + Duration::from_secs(10);
    while visitor().text().contains("as many connections") {
        assert!(std::time::Instant::now() < until, "his place stays taken");
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_socket_nobody_listens_on_is_replaced_and_one_that_is_in_use_is_left_alone() {
    let scratch = Scratch::new("bind");
    let path = scratch.path().join("sock");
    let first = bind(&path).unwrap();
    assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o660);
    let error = bind(&path).unwrap_err();
    assert!(error.contains("is in use") && error.contains("another azrun"), "{error}");
    drop(first);
    let again = bind(&path).unwrap();
    drop(again);
}

#[test]
fn stopping_the_server_removes_the_socket_and_ends_the_loop() {
    let running = running(test_limits());
    assert!(running.socket.exists());
    running.server.stop();
    running.server.wait();
    assert!(!running.socket.exists());
    assert!(client::get_of_all(&running.socket, "/v1/health").is_err());
}

#[test]
fn a_version_is_announced_with_the_call_the_proxy_makes() {
    let running = running(test_limits());
    let dir = version_dir(&running.rig, 4, "memory_mb = 64", "", "");
    let call = Announce { site: "blog.test".to_string(), version: 4, dir, mode: crate::plan::Mode::Candidate, secrets: vec![("APP_SECRET".to_string(), "abc".to_string())], relay: None, outside: None, apart: false };
    let reply = client::post_json(&running.socket, &running.network, "/v1/version", &call.to_json()).unwrap();
    assert_eq!(reply.status, 200, "{}", reply.text());
    assert_eq!(reply.json().unwrap()["version"], 4);
}

#[test]
fn calls_of_functions_that_wait_take_no_place_from_the_pages() {
    use crate::{
        bridge::Link,
        functions::{
            guest,
            pool::{Call, Failure},
        },
    };
    let running = running(Limits { connections: 2, sandboxes_per_site: 1, function_connections: 5, function_queue_seconds: 60, ..test_limits() });
    let link = Link::new(running.socket.clone(), running.network.clone());
    let set = guest::set("shop.test", 1, running.rig.scratch.path());
    assert_eq!(link.announce_functions(&set).unwrap()["functions"], 2);
    assert_eq!(link.state(None).unwrap()["server_functions"], true);
    let call = |input: serde_json::Value| {
        let identity = serde_json::json!({ "sub": "u7" });
        link.call_function(&Call { site: "shop.test", version: 1, name: "test.run", input: &input, identity: &identity, hook: None, until: std::time::Instant::now() + Duration::from_secs(60) }).unwrap()
    };
    let done = call(serde_json::json!({ "do": "echo", "n": 4 })).unwrap();
    assert_eq!((&done.answer["input"]["n"], &done.answer["identity"]["sub"]), (&serde_json::json!(4), &serde_json::json!("u7")));
    let results: Vec<_> = thread::scope(|scope| {
        // One after the other: until its head is read a connection is one like any other.
        let calls: Vec<_> = (0..8)
            .map(|_| {
                thread::sleep(Duration::from_millis(50));
                scope.spawn(|| call(serde_json::json!({ "do": "slow", "ms": 1500 })))
            })
            .collect();
        thread::sleep(Duration::from_millis(200));
        // Five calls are open, one runs and four wait, and a page would still get through.
        assert_eq!(client::get_of_all(&running.socket, "/v1/health").unwrap().status, 200);
        calls.into_iter().map(|call| call.join().unwrap()).collect()
    });
    let turned_away = results.iter().filter(|result| matches!(result, Err(Failure::Busy { retry_after_s: 2 }))).count();
    assert_eq!((results.iter().filter(|result| result.is_ok()).count(), turned_away), (5, 3));
    assert!(link.logs("shop.test", 50).unwrap().contains("function test.run v1: ok"));
    assert_eq!(link.stop_functions("shop.test", 1).unwrap()["state"], "stopping");
    assert_eq!(call(serde_json::json!({ "do": "echo" })), Err(Failure::Gone));
}

/// An app that has started thousands of threads leaves none for the runner. The question of systemd whether the runner works got no answer then, and
/// the runner was started again with every app of every site.
#[test]
fn a_runner_that_gets_no_more_threads_still_answers_whether_it_works() {
    fn the_first_only(name: &str, work: Box<dyn FnOnce() + Send>) -> io::Result<()> {
        if name == "azrun-connection" { Err(io::ErrorKind::WouldBlock.into()) } else { system_threads(name, work) }
    }
    let rig = crate::testkit::rig(test_limits());
    let networks = Networks::new(rig.ctx.in_the_home(rig.ctx.home.clone()), azlin_sdt::sitemeta::Mode::Author);
    let (known, new) = (crate::testkit::network(1), crate::testkit::network(2));
    drop(networks.of(&known).unwrap());
    let socket = rig.scratch.path().join("s");
    let listener = bind(&socket).unwrap();
    let stopping = Arc::new(AtomicBool::new(false));
    let (its_networks, its_stopping) = (Arc::clone(&networks), Arc::clone(&stopping));
    let door = thread::spawn(move || accept_loop(&its_networks, &listener, &its_stopping, Began::ByHand, the_first_only));
    for _ in 0..3 {
        assert_eq!(client::get_of_all(&socket, "/v1/state").unwrap().status, 200);
        assert_eq!(client::get(&socket, &known, "/v1/state").unwrap().status, 200);
    }
    // The runner of a network that begins now would have no thread for its housekeeping, for as long as it is there.
    assert_eq!(client::get(&socket, &new, "/v1/state").unwrap().status, 503);
    assert!(!networks.knows(&new));
    let visitor = client::call(&socket, "GET", "/", &[("X-Azrun-Site", "blog.test"), (crate::network::HEADER, known.as_str())], b"", Duration::from_secs(10)).unwrap();
    assert_eq!((visitor.status, visitor.header(crate::forward::REFUSAL_HEADER)), (503, Some("not-known")), "another server may be asked: {}", visitor.text());
    // What may take its time is refused, or the next question would wait behind it.
    for path in ["/v1/call", "/v1/version"] {
        assert_eq!(client::post_json(&socket, &known, path, "{}").unwrap().status, 503, "{path}");
    }
    assert_eq!(client::get_of_all(&socket, "/v1/health").unwrap().status, 200);
    stopping.store(true, Ordering::SeqCst);
    let _ = UnixStream::connect(&socket);
    door.join().unwrap();
    networks.shutdown();
}
