//! The helper of a cache folder, against a server on this machine that keeps connections and counts them.

use std::{
    io::{Read, Write},
    net::TcpListener,
    sync::atomic::AtomicUsize,
};

use super::*;
#[cfg(unix)]
use crate::scratch::Kept;
use crate::scratch::Scratch;

/// A helper keeps the pool list for ten minutes.
const LONG: Duration = Duration::from_secs(600);

/// A folder of this test run, as a path from the package folder (where cargo runs the tests). The path of a Unix socket is limited
/// to about 100 bytes, and a path from the package folder keeps the socket short in a checkout of any depth.
fn folder(name: &str) -> Scratch {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    name.hash(&mut hasher);
    let folder = PathBuf::from(format!("../../target/h{:08x}-{}", hasher.finish() as u32, std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).expect("the test runs in the folder of the package: cargo test starts it there");
    Scratch::new(folder)
}

/// A host that keeps connections open, counts them and the requests, and answers the pool list with an ETag.
struct Upstream {
    url: String,
    accepted: Arc<AtomicUsize>,
    requests: Arc<AtomicUsize>,
    /// The request heads, one text for each request.
    heads: Arc<Mutex<Vec<String>>>,
    /// The serial of the pool list the host serves; the tags and the bodies of the two files follow it.
    serial: Arc<AtomicUsize>,
}

fn upstream() -> Upstream {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (accepted, requests, heads) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)), Arc::new(Mutex::new(Vec::new())));
    let serial = Arc::new(AtomicUsize::new(1));
    let (a, r, h, current) = (accepted.clone(), requests.clone(), heads.clone(), serial.clone());
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            a.fetch_add(1, Ordering::SeqCst);
            let (r, h, current) = (r.clone(), h.clone(), current.clone());
            thread::spawn(move || {
                let mut text = String::new();
                loop {
                    let mut buffer = [0u8; 4096];
                    let n = stream.read(&mut buffer).unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    text.push_str(&String::from_utf8_lossy(&buffer[..n]));
                    while let Some(end) = text.find("\r\n\r\n") {
                        let head: String = text.drain(..end + 4).collect();
                        r.fetch_add(1, Ordering::SeqCst);
                        h.lock().unwrap().push(head.clone());
                        let path = head.split_whitespace().nth(1).unwrap_or("").to_string();
                        let serial = current.load(Ordering::SeqCst);
                        let pool = match path.as_str() {
                            "/v2/pool-list" => Some((format!("\"l{serial}\""), format!("list{serial}"))),
                            "/v2/pool-list.sig" => Some((format!("\"s{serial}\""), format!("sig{serial}"))),
                            _ => None,
                        };
                        let answer = if let Some((tag, body)) = pool {
                            if head.to_ascii_lowercase().contains(&format!("if-none-match: {tag}")) {
                                format!("HTTP/1.1 304 Not Modified\r\nETag: {tag}\r\nContent-Length: 0\r\n\r\n")
                            } else {
                                format!("HTTP/1.1 200 OK\r\nETag: {tag}\r\nContent-Length: {}\r\n\r\n{body}", body.len())
                            }
                        } else {
                            "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhi".to_string()
                        };
                        if stream.write_all(answer.as_bytes()).is_err() {
                            return;
                        }
                    }
                }
            });
        }
    });
    Upstream { url, accepted, requests, heads, serial }
}

fn closed_url() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    format!("http://{}", listener.local_addr().unwrap())
}

/// A helper of `cache_dir` that runs in a thread of this test; `idle` is its idle time.
fn start(node: &Path, cache: &Path, kind: Kind, remote: &Remote, idle: u64, revalidate: Duration) -> thread::JoinHandle<()> {
    start_at(Paths::new(node, cache), cache, kind, remote, idle, revalidate)
}

/// A helper like `start` that serves at `paths`.
fn start_at(paths: Paths, cache: &Path, kind: Kind, remote: &Remote, idle: u64, revalidate: Duration) -> thread::JoinHandle<()> {
    let settings = Settings {
        remote: remote.clone(),
        idle: Duration::from_secs(idle),
        cache_dir: cache.to_path_buf(),
        paths,
        kind,
        revalidate,
    };
    thread::spawn(move || serve(settings).unwrap())
}

fn wait_for_helper(paths: &Paths, kind: Kind) {
    for _ in 0..200 {
        if connect(paths, kind).is_ok() {
            return;
        }
        thread::sleep(Duration::from_millis(25));
    }
    panic!("no helper answered");
}

fn get(url: &str, path: &str, seconds: u64) -> Call<'static> {
    let url: &'static str = Box::leak(format!("{url}{path}").into_boxed_str());
    Call { method: "GET", url, headers: &[], body: None, seconds, most: 1 << 20, redirects: 0 }
}

fn kinds() -> Vec<Kind> {
    if cfg!(unix) {
        vec![Kind::Unix, Kind::Loopback]
    } else {
        vec![Kind::Loopback]
    }
}

fn found(outcome: Outcome) -> ViaHelper {
    match outcome {
        Outcome::Found(via) => via,
        Outcome::Starting => panic!("no helper answered: one is starting"),
        Outcome::Direct => panic!("the helper is not used"),
    }
}

#[test]
fn a_system_that_leaves_rights_unchecked_says_so_and_icacls_gets_one_entry_for_the_user() {
    let folder = Path::new("run-folder");
    assert_eq!(rights_note_for(true, folder), None);
    let note = rights_note_for(false, folder).unwrap();
    assert_eq!(note, "the access rights of run-folder are not checked on this system");
    // the note of this system follows the platform
    let paths = Paths::new(Path::new("node"), Path::new("cache"));
    assert_eq!(paths.rights_note().is_some(), !cfg!(unix));
    // one access entry: the user with full control, and the entries of the folder above cut off
    let arguments = icacls_arguments(Path::new("run\\x.port"), "felix").unwrap();
    assert_eq!(arguments, ["run\\x.port", "/inheritance:r", "/grant:r", "felix:F"]);
    for hostile in ["", "a:b", "a/b", "a\\b", "a,b", "a\"b", "a*", "a?b", "a<b", "a|b", "a\nb"] {
        let why = icacls_arguments(Path::new("x"), hostile).unwrap_err();
        assert!(why.contains("cannot go into an icacls grant"), "{hostile:?}: {why}");
    }
    // a system with the mode of a file leaves the grant undone
    #[cfg(not(windows))]
    assert_eq!(restrict_to_user(Path::new("no-such-file")), None);
}

#[test]
fn the_helper_sends_the_requests_of_a_wrapper_on_one_connection_to_the_host_and_ends_when_asked() {
    for kind in kinds() {
        let name = format!("one-connection-{kind:?}");
        let (node, cache) = (folder(&name), folder(&format!("{name}-cache")));
        let host = upstream();
        let remote = Remote { url: host.url.clone(), seconds: 4 };
        let helper = start(&node, &cache, kind, &remote, 60, LONG);
        let paths = Paths::new(&node, &cache);
        wait_for_helper(&paths, kind);
        let via = found(find(&paths, kind, &remote, &cache, &|| panic!("a helper runs: none is started")));
        for n in 0..5 {
            let reply = via.send(&get(&host.url, &format!("/v2/entries/pool/k{n}"), 4)).unwrap();
            assert_eq!((reply.status, reply.body.as_slice()), (200, b"hi".as_slice()));
        }
        assert_eq!(host.requests.load(Ordering::SeqCst), 5);
        assert_eq!(host.accepted.load(Ordering::SeqCst), 1, "five requests of a wrapper make one connection to the host ({kind:?})");
        // the lines of the helper are the lines of a wrapper: the first request made the connection, the others used it
        let log = fs::read_to_string(cache.join("http.log")).unwrap();
        let words: Vec<&str> = log.lines().map(|l| l.split('\t').nth(2).unwrap()).collect();
        assert_eq!(words, ["new", "reused", "reused", "reused", "reused"], "{log}");
        // a request that names another host is refused: the helper speaks for one
        assert!(via.send(&get("http://127.0.0.1:9", "/v2/x", 2)).is_err());
        let (stream, _) = connect(&paths, kind).unwrap();
        ask_to_end(stream);
        helper.join().unwrap();
        assert!(!paths.socket.exists() && !paths.port.exists(), "the helper takes its socket away when it ends");
        // the helper writes the cache folder in one place, the stats file; its socket and its lock are in the run folder of the node
        let listed = |dir: &Path| {
            let mut names: Vec<String> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
            names.sort();
            names
        };
        assert_eq!(listed(&cache), ["http.log"], "{kind:?}");
        assert!(listed(&paths.folder).iter().all(|n| n.ends_with(".lock")), "{:?}", listed(&paths.folder));
    }
}

#[test]
fn a_helper_that_is_idle_ends_and_the_next_wrapper_starts_a_new_one_without_waiting_for_it() {
    let (node, cache) = (folder("idle"), folder("idle-cache"));
    let host = upstream();
    let remote = Remote { url: host.url.clone(), seconds: 4 };
    let kind = kinds()[0];
    let helper = start(&node, &cache, kind, &remote, 1, LONG);
    let paths = Paths::new(&node, &cache);
    wait_for_helper(&paths, kind);
    let began = Instant::now();
    helper.join().unwrap();
    assert!(began.elapsed() < Duration::from_secs(4), "{:?}", began.elapsed());
    // the helper has ended: this wrapper makes its request itself, and one helper is started
    let started = AtomicUsize::new(0);
    let second: Mutex<Option<thread::JoinHandle<()>>> = Mutex::new(None);
    let outcome = find(&paths, kind, &remote, &cache, &|| {
        started.fetch_add(1, Ordering::SeqCst);
        *second.lock().unwrap() = Some(start(&node, &cache, kind, &remote, 60, LONG));
    });
    assert!(matches!(outcome, Outcome::Starting));
    assert_eq!(started.load(Ordering::SeqCst), 1);
    // the next wrapper finds it
    wait_for_helper(&paths, kind);
    let via = found(find(&paths, kind, &remote, &cache, &|| panic!("a helper runs")));
    assert_eq!(via.send(&get(&host.url, "/v2/x", 4)).unwrap().status, 200);
    let (stream, _) = connect(&paths, kind).unwrap();
    ask_to_end(stream);
    second.lock().unwrap().take().unwrap().join().unwrap();
}

#[cfg(unix)]
#[test]
fn a_helper_waits_for_a_lock_that_a_child_keeps_and_then_serves() {
    let (node, cache) = (folder("kept"), folder("kept-cache"));
    let host = upstream();
    let remote = Remote { url: host.url.clone(), seconds: 4 };
    let kind = kinds()[0];
    let mut paths = Paths::new(&node, &cache);
    paths.prepare().unwrap();
    paths.lock_wait = Duration::from_secs(10);
    let freed = Kept::lock(&paths.lock).release_after(Duration::from_millis(100));
    let helper = start_at(paths.clone(), &cache, kind, &remote, 60, LONG);
    wait_for_helper(&paths, kind);
    let (stream, _) = connect(&paths, kind).unwrap();
    ask_to_end(stream);
    helper.join().unwrap();
    assert!(freed.join().unwrap());
}

#[cfg(unix)]
#[test]
fn a_wrapper_waits_for_a_lock_that_a_child_keeps_and_starts_the_helper() {
    let (node, cache) = (folder("kept-find"), folder("kept-find-cache"));
    let remote = Remote { url: closed_url(), seconds: 4 };
    let mut paths = Paths::new(&node, &cache);
    paths.prepare().unwrap();
    paths.lock_wait = Duration::from_secs(10);
    let freed = Kept::lock(&paths.lock).release_after(Duration::from_millis(100));
    let started = AtomicUsize::new(0);
    let outcome = find(&paths, kinds()[0], &remote, &cache, &|| {
        started.fetch_add(1, Ordering::SeqCst);
    });
    assert!(matches!(outcome, Outcome::Starting));
    assert_eq!(started.load(Ordering::SeqCst), 1, "the lock is free when the child runs its program, so a helper is started");
    assert!(freed.join().unwrap());
}

#[cfg(unix)]
#[test]
fn a_socket_that_nobody_listens_at_is_removed_and_one_helper_is_started() {
    let (node, cache) = (folder("stale"), folder("stale-cache"));
    let remote = Remote { url: upstream().url, seconds: 4 };
    let paths = Paths::new(&node, &cache);
    paths.prepare().unwrap();
    // a helper that crashed leaves its socket file behind
    drop(std::os::unix::net::UnixListener::bind(&paths.socket).unwrap());
    assert!(paths.socket.exists());
    let started = AtomicUsize::new(0);
    let outcome = find(&paths, Kind::Unix, &remote, &cache, &|| {
        started.fetch_add(1, Ordering::SeqCst);
        assert!(!paths.socket.exists(), "the stale socket is gone before the new helper starts");
    });
    assert!(matches!(outcome, Outcome::Starting));
    assert_eq!(started.load(Ordering::SeqCst), 1);
}

#[cfg(unix)]
#[test]
fn a_helper_with_a_lower_protocol_number_is_asked_to_end_and_a_new_one_is_started() {
    let (node, cache) = (folder("older"), folder("older-cache"));
    let remote = Remote { url: upstream().url, seconds: 4 };
    let paths = Paths::new(&node, &cache);
    paths.prepare().unwrap();
    let listener = std::os::unix::net::UnixListener::bind(&paths.socket).unwrap();
    let asked = Arc::new(AtomicBool::new(false));
    let seen = asked.clone();
    let url = remote.url.clone();
    let socket = paths.socket.clone();
    let old = thread::spawn(move || {
        // an old helper: greets with protocol 0, and goes when it is asked
        while let Ok((stream, _)) = listener.accept() {
            let mut stream = Stream::Unix(stream);
            if read_frame(&mut stream).is_err() {
                continue;
            }
            write_frame(&mut stream, &json!({"hello": {"protocol": 0, "version": "old", "remote": url}}), &[]).unwrap();
            if let Ok((head, _)) = read_frame(&mut stream) {
                if head["op"] == "exit" {
                    seen.store(true, Ordering::SeqCst);
                    write_frame(&mut stream, &json!({"bye": true}), &[]).unwrap();
                    let _ = fs::remove_file(&socket);
                    return;
                }
            }
        }
    });
    let started = AtomicUsize::new(0);
    let outcome = find(&paths, Kind::Unix, &remote, &cache, &|| {
        started.fetch_add(1, Ordering::SeqCst);
    });
    old.join().unwrap();
    assert!(matches!(outcome, Outcome::Starting));
    assert!(asked.load(Ordering::SeqCst), "the old helper was asked to end");
    assert_eq!(started.load(Ordering::SeqCst), 1);
}

#[test]
fn a_helper_of_another_remote_is_left_alone_and_the_wrapper_sends_its_requests_itself() {
    let (node, cache) = (folder("other-remote"), folder("other-remote-cache"));
    let host = upstream();
    let remote = Remote { url: host.url.clone(), seconds: 4 };
    let kind = kinds()[0];
    let helper = start(&node, &cache, kind, &remote, 60, LONG);
    let paths = Paths::new(&node, &cache);
    wait_for_helper(&paths, kind);
    let other = Remote { url: "http://127.0.0.1:1".to_string(), seconds: 4 };
    assert!(matches!(find(&paths, kind, &other, &cache, &|| panic!("a helper runs")), Outcome::Direct));
    let (stream, _) = connect(&paths, kind).unwrap();
    ask_to_end(stream);
    helper.join().unwrap();
}

#[test]
fn a_host_that_is_down_costs_one_bounded_wait_and_then_the_helper_answers_at_once_with_a_growing_back_off() {
    let (node, cache) = (folder("down"), folder("down-cache"));
    let remote = Remote { url: closed_url(), seconds: 2 };
    let kind = kinds()[0];
    let helper = start(&node, &cache, kind, &remote, 60, LONG);
    let paths = Paths::new(&node, &cache);
    wait_for_helper(&paths, kind);
    let via = found(find(&paths, kind, &remote, &cache, &|| panic!("a helper runs")));
    let began = Instant::now();
    let first = via.send(&get(&remote.url, "/v2/x", 2)).unwrap_err();
    assert!(began.elapsed() < Duration::from_secs(7), "{:?}", began.elapsed());
    assert_eq!(via.back_off_s(), Some(60), "{first}");
    let again = Instant::now();
    for _ in 0..60 {
        let second = via.send(&get(&remote.url, "/v2/x", 2)).unwrap_err();
        assert!(second.contains("leaves it alone"), "{second}");
    }
    assert!(again.elapsed() < Duration::from_secs(60), "the helper answers at once, and does not wait two seconds each time: {:?}", again.elapsed());
    assert!(via.back_off_s().is_some_and(|s| (1..=60).contains(&s)));
    let (stream, _) = connect(&paths, kind).unwrap();
    ask_to_end(stream);
    helper.join().unwrap();
}

#[test]
fn the_back_off_grows_from_a_minute_to_ten_and_the_first_success_resets_it() {
    assert_eq!((1..=7).map(back_off_after).collect::<Vec<_>>(), [60, 120, 240, 480, 600, 600, 600]);
    let mut reach = Reach::default();
    let now = Instant::now();
    assert!(reach.first_wait(now), "a helper with no answer yet waits three times");
    assert_eq!(reach.failed(now), 60);
    assert_eq!(reach.failed(now), 120);
    assert!(reach.left(now).is_some_and(|s| s >= 119));
    assert!(reach.left(now + Duration::from_secs(121)).is_none());
    reach.succeeded(now);
    assert!(reach.left(now).is_none());
    assert!(!reach.first_wait(now + Duration::from_secs(10)));
    assert!(reach.first_wait(now + Duration::from_secs(QUIET_S + 1)), "after a quiet minute the first request waits three times again");
    assert_eq!(reach.failed(now), 60, "a success starts the count again");
}

#[test]
fn the_pool_list_is_kept_in_memory_and_asked_for_again_with_its_etag() {
    // kept for 600 s: one request to the host for three of the wrapper
    let (node, cache) = (folder("etag"), folder("etag-cache"));
    let host = upstream();
    let remote = Remote { url: host.url.clone(), seconds: 4 };
    let kind = kinds()[0];
    let helper = start(&node, &cache, kind, &remote, 60, LONG);
    let paths = Paths::new(&node, &cache);
    wait_for_helper(&paths, kind);
    let via = found(find(&paths, kind, &remote, &cache, &|| panic!("a helper runs")));
    for _ in 0..3 {
        let reply = via.send(&get(&host.url, "/v2/pool-list", 4)).unwrap();
        assert_eq!((reply.status, reply.body.as_slice()), (200, b"list1".as_slice()));
    }
    assert_eq!(host.requests.load(Ordering::SeqCst), 1);
    let (stream, _) = connect(&paths, kind).unwrap();
    ask_to_end(stream);
    helper.join().unwrap();
    // kept for 0 s: every request is asked for again with the ETag, the host answers 304, and the wrapper still gets the list with status 200
    let (node, cache) = (folder("etag0"), folder("etag0-cache"));
    let host = upstream();
    let remote = Remote { url: host.url.clone(), seconds: 4 };
    let helper = start(&node, &cache, kind, &remote, 60, Duration::ZERO);
    let paths = Paths::new(&node, &cache);
    wait_for_helper(&paths, kind);
    let via = found(find(&paths, kind, &remote, &cache, &|| panic!("a helper runs")));
    for _ in 0..3 {
        let reply = via.send(&get(&host.url, "/v2/pool-list", 4)).unwrap();
        assert_eq!((reply.status, reply.body.as_slice()), (200, b"list1".as_slice()));
    }
    let heads = host.heads.lock().unwrap().clone();
    assert_eq!(heads.len(), 3);
    assert!(!heads[0].to_ascii_lowercase().contains("if-none-match"));
    assert!(heads[1..].iter().all(|h| h.to_ascii_lowercase().contains("if-none-match: \"l1\"")), "{heads:?}");
    let (stream, _) = connect(&paths, kind).unwrap();
    ask_to_end(stream);
    helper.join().unwrap();
}

#[test]
fn the_list_and_the_signature_the_helper_gives_are_of_one_serial_when_a_new_serial_comes() {
    let (node, cache) = (folder("serial"), folder("serial-cache"));
    let host = upstream();
    let remote = Remote { url: host.url.clone(), seconds: 4 };
    let kind = kinds()[0];
    let helper = start(&node, &cache, kind, &remote, 60, Duration::from_millis(1500));
    let paths = Paths::new(&node, &cache);
    wait_for_helper(&paths, kind);
    let via = found(find(&paths, kind, &remote, &cache, &|| panic!("a helper runs")));
    let text = |via: &ViaHelper, path: &str| String::from_utf8(via.send(&get(&host.url, path, 4)).unwrap().body).unwrap();
    // the signature is kept 0.9 s after the list, so when the list is old (1.5 s) the signature is still kept
    assert_eq!(text(&via, "/v2/pool-list"), "list1");
    thread::sleep(Duration::from_millis(900));
    assert_eq!(text(&via, "/v2/pool-list.sig"), "sig1");
    host.serial.store(2, Ordering::SeqCst);
    thread::sleep(Duration::from_millis(900));
    // the list is asked for again and is of serial 2; the signature that was kept is of serial 1 and goes with the old list
    assert_eq!(text(&via, "/v2/pool-list"), "list2");
    assert_eq!(text(&via, "/v2/pool-list.sig"), "sig2");
    let (stream, _) = connect(&paths, kind).unwrap();
    ask_to_end(stream);
    helper.join().unwrap();
}

#[cfg(unix)]
#[test]
fn the_run_folder_and_the_socket_belong_to_the_user_alone() {
    use std::os::unix::fs::PermissionsExt;
    let (node, cache) = (folder("modes"), folder("modes-cache"));
    let remote = Remote { url: upstream().url, seconds: 4 };
    let helper = start(&node, &cache, Kind::Unix, &remote, 60, LONG);
    let paths = Paths::new(&node, &cache);
    wait_for_helper(&paths, Kind::Unix);
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!((mode(&paths.folder), mode(&paths.socket)), (0o700, 0o600));
    // a folder that other users can enter is closed again before it is used
    fs::set_permissions(&paths.folder, fs::Permissions::from_mode(0o755)).unwrap();
    paths.prepare().unwrap();
    assert_eq!(mode(&paths.folder), 0o700);
    let (stream, _) = connect(&paths, Kind::Unix).unwrap();
    ask_to_end(stream);
    helper.join().unwrap();
}

#[test]
fn a_loopback_connection_without_the_token_of_the_helper_is_refused() {
    let (node, cache) = (folder("token"), folder("token-cache"));
    let remote = Remote { url: upstream().url, seconds: 4 };
    let helper = start(&node, &cache, Kind::Loopback, &remote, 60, LONG);
    let paths = Paths::new(&node, &cache);
    wait_for_helper(&paths, Kind::Loopback);
    let port: u16 = fs::read_to_string(&paths.port).unwrap().lines().next().unwrap().parse().unwrap();
    let mut stranger = Stream::Tcp(TcpStream::connect(("127.0.0.1", port)).unwrap());
    write_frame(&mut stranger, &json!({"hello": {"protocol": PROTOCOL, "token": "not-the-token"}}), &[]).unwrap();
    let (head, _) = read_frame(&mut stranger).unwrap();
    assert!(head["error"].as_str().is_some_and(|e| e.contains("token")), "{head}");
    assert!(head.get("hello").is_none());
    // a greeting that says that 64 MB follow: the helper takes no memory for it and hangs up
    let mut large = Stream::Tcp(TcpStream::connect(("127.0.0.1", port)).unwrap());
    let greeting = serde_json::to_vec(&json!({"hello": {"protocol": PROTOCOL, "token": "not-the-token"}})).unwrap();
    let length = u32::try_from(greeting.len()).unwrap().to_be_bytes();
    large.write_all(&[&length[..], &greeting, &(MOST_BODY_BYTES as u64).to_be_bytes()].concat()).unwrap();
    large.set_read_timeout(Some(Duration::from_secs(4))).unwrap();
    assert_eq!(read_frame(&mut large).unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
    let (stream, _) = connect(&paths, Kind::Loopback).unwrap();
    ask_to_end(stream);
    helper.join().unwrap();
}

#[test]
fn the_token_is_64_hex_digits_of_the_random_source_and_two_tokens_differ() {
    let (first, second) = (random_token().unwrap(), random_token().unwrap());
    for token in [&first, &second] {
        assert_eq!(token.len(), 64, "{token}");
        assert!(token.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)), "{token}");
    }
    assert_ne!(first, second);
}

#[test]
fn only_the_whole_token_is_the_token() {
    let made = random_token().unwrap();
    assert!(is_token(&made, Some(&made)));
    assert!(!is_token(&made, None));
    assert!(!is_token(&made, Some("")));
    assert!(!is_token(&made, Some(&made[..63])));
    assert!(!is_token(&made, Some(&format!("{made}0"))));
    let mut other = made.clone().into_bytes();
    other[63] = if other[63] == b'0' { b'1' } else { b'0' };
    assert!(!is_token(&made, Some(std::str::from_utf8(&other).unwrap())));
}

#[test]
fn a_request_goes_to_the_host_of_the_cache_only() {
    let base = "https://cache.azlin.io";
    for good in [
        "https://cache.azlin.io",
        "https://cache.azlin.io/",
        "https://cache.azlin.io/v2/pool-list",
        "https://cache.azlin.io/v2/entries/rust/abc?x=1",
        "https://cache.azlin.io?x=1",
        "https://CACHE.azlin.io/v2/pool-list",
    ] {
        assert!(is_below(base, good), "{good}");
    }
    for bad in [
        "https://cache.azlin.io.evil.example/",
        "https://cache.azlin.io.evil.example/v2/pool-list",
        "https://cache.azlin.iox/v2",
        "https://cache.azlin.io@evil.example/v2",
        "https://cache.azlin.io:443@evil.example/",
        "https://user@cache.azlin.io/v2",
        "https://cache.azlin.io\\@evil.example/",
        "https://cache.azlin.io:8443/v2",
        "http://cache.azlin.io/v2",
        "https://evil.example/https://cache.azlin.io",
        "https://cache.azlin.io/v2\nHost: evil",
        "https://cache.azlin.io /v2",
        "https://",
        "cache.azlin.io/v2",
        "",
    ] {
        assert!(!is_below(base, bad), "{bad}");
    }
    // a path in the address of the cache continues at a slash
    let below = "https://cache.example/team/a";
    assert!(is_below(below, "https://cache.example/team/a"));
    assert!(is_below(below, "https://cache.example/team/a/v2/pool-list"));
    assert!(is_below("https://cache.example/team/a/", "https://cache.example/team/a/v2"));
    assert!(!is_below(below, "https://cache.example/team/ab"));
    // a path that climbs out of the base on the server is another address, whatever the spelling
    for climbing in ["/team/a/../b", "/team/a/%2e%2e/b", "/team/a/%2E%2e/b", "/team/a/.%2e/b", "/team/a/..", "/team/a/..%2fb", "/team/a%2f..%2fb", "/team/a/b%5cc"] {
        assert!(!is_below(below, &format!("https://cache.example{climbing}")), "{climbing}");
    }
    assert!(is_below(below, "https://cache.example/team/a/b.c/..d/e?x=../y"), "dots inside a name and in a query are plain text");
    assert!(!is_below(below, "https://cache.example/team"));
    assert!(!is_below(below, "https://cache.example/"));
    // a user part makes another address, also when the cache itself is named with one
    assert!(!is_below("https://user@cache.example", "https://user@cache.example/v2"));
}

#[test]
fn the_file_of_the_token_is_private_from_its_first_byte_and_an_old_file_is_replaced() {
    let node = folder("private-file");
    let path = node.join("port");
    fs::write(&path, "old\n").unwrap();
    write_private(&path, "4000\ntoken\n").unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "4000\ntoken\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }
    // a link of an earlier run is replaced, its target is left as it was
    #[cfg(unix)]
    {
        let target = node.join("target");
        fs::write(&target, "kept").unwrap();
        fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink(&target, &path).unwrap();
        write_private(&path, "new\n").unwrap();
        assert_eq!(fs::read_to_string(&target).unwrap(), "kept");
        assert_eq!(fs::read_to_string(&path).unwrap(), "new\n");
        assert!(!fs::symlink_metadata(&path).unwrap().file_type().is_symlink());
    }
}

#[cfg(unix)]
#[test]
fn a_file_of_the_token_has_mode_0600_at_every_look_while_it_is_written() {
    use std::os::unix::fs::PermissionsExt;
    let node = folder("private-first-byte");
    let stop = std::sync::atomic::AtomicBool::new(false);
    let text = "4000\ntoken\n".repeat(20_000);
    let seen_open = std::thread::scope(|scope| {
        let watcher = scope.spawn(|| {
            let mut open = 0usize;
            while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                for entry in fs::read_dir(&node).unwrap().flatten() {
                    if let Ok(meta) = fs::symlink_metadata(entry.path()) {
                        if meta.is_file() && meta.permissions().mode() & 0o077 != 0 {
                            open += 1;
                        }
                    }
                }
            }
            open
        });
        for n in 0..300 {
            write_private(&node.join(format!("port-{}", n % 7)), &text).unwrap();
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        watcher.join().unwrap()
    });
    assert_eq!(seen_open, 0, "a watcher that lists the folder while the file is written finds a mode of 0600 each time");
}

#[test]
fn a_wrapper_whose_helper_is_gone_makes_the_request_itself() {
    let (node, cache) = (folder("gone"), folder("gone-cache"));
    let host = upstream();
    let remote = Remote { url: host.url.clone(), seconds: 4 };
    let kind = kinds()[0];
    let helper = start(&node, &cache, kind, &remote, 60, LONG);
    let paths = Paths::new(&node, &cache);
    wait_for_helper(&paths, kind);
    let via = found(find(&paths, kind, &remote, &cache, &|| panic!("a helper runs")));
    assert_eq!(via.send(&get(&host.url, "/v2/x", 4)).unwrap().status, 200);
    let (stream, _) = connect(&paths, kind).unwrap();
    ask_to_end(stream);
    helper.join().unwrap();
    // the connection the wrapper held is closed now; its next request goes direct and gets the answer
    let reply = via.send(&get(&host.url, "/v2/y", 4)).unwrap();
    assert_eq!((reply.status, reply.body.as_slice()), (200, b"hi".as_slice()));
    assert_eq!(host.requests.load(Ordering::SeqCst), 2);
}

#[test]
fn a_node_folder_with_a_long_path_uses_the_loopback_socket_in_the_wrapper_and_in_the_helper() {
    let deep = folder("deep-node");
    let node = deep.join("n".repeat(120));
    let cache = folder("deep-cache");
    let paths = Paths::new(&node, &cache);
    assert!(paths.socket.as_os_str().len() > 100);
    assert_eq!(Kind::chosen(&|_| None, &paths), Kind::Loopback);
    let keep1 = folder("short-node");
    let short = Paths::new(&keep1, &cache);
    assert_eq!(Kind::chosen(&|_| None, &short), Kind::here(&|_| None));
    assert_eq!(Kind::chosen(&|name| (name == "AZCI_CACHE_HELPER_SOCKET").then(|| "loopback".to_string()), &short), Kind::Loopback);
}

#[test]
fn the_idle_time_and_the_switch_come_from_the_environment_inside_their_limits() {
    assert_eq!((idle_from(None), idle_from(Some("0")), idle_from(Some("90000")), idle_from(Some("soon")), idle_from(Some("30"))), (600, 1, 86_400, 600, 30));
    let named = |value: &'static str| move |name: &str| (name == "AZCI_CACHE_HELPER").then(|| value.to_string());
    assert!(wanted(&|_| None) && wanted(&named("on")));
    assert!(!wanted(&named("off")) && !wanted(&named("0")));
}
