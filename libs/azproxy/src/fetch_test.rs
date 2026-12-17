use azul_storage::{testing::TempDir, HttpCall, HttpReply};

use super::*;
use crate::link_sim::{Fault, LinkSim};

const ID: &str = "abcdefghijkl";

fn link() -> PublicLink {
    PublicLink { origin: "https://sim.test".to_string(), id: ID.to_string() }
}

struct Setup {
    dir: TempDir,
    sim: std::sync::Arc<LinkSim>,
    limits: Limits,
}

fn setup() -> Setup {
    Setup { dir: TempDir::new("azproxy-fetch"), sim: LinkSim::new(), limits: Limits::default() }
}

impl Setup {
    fn fetch(&self, known: Option<&str>) -> Result<Fetched, Failure> {
        LinkFetch { transport: &*self.sim, link: &link(), limits: &self.limits }.fetch(known, &self.part())
    }

    fn part(&self) -> std::path::PathBuf {
        self.dir.path().join("download.part")
    }

}

fn bytes_of(length: usize) -> Vec<u8> {
    (0..length).map(|at| (at % 251) as u8).collect()
}

#[test]
fn a_small_object_is_taken_whole_with_its_etag() {
    let setup = setup();
    setup.sim.put(ID, b"a small page");
    let Fetched::Downloaded { etag, size } = setup.fetch(None).unwrap() else { panic!("not downloaded") };
    assert_eq!(size, 12);
    assert!(etag.starts_with('"'));
    assert_eq!(std::fs::read(setup.part()).unwrap(), b"a small page");
    let seen = setup.sim.seen();
    assert_eq!((seen.len(), seen[0].range.as_deref(), seen[0].if_none_match.as_deref()), (1, Some("bytes=0-4194303"), None));
}

#[test]
fn a_known_etag_that_still_holds_is_304_and_writes_nothing() {
    let setup = setup();
    setup.sim.put(ID, b"a small page");
    let Fetched::Downloaded { etag, .. } = setup.fetch(None).unwrap() else { panic!() };
    std::fs::remove_file(setup.part()).unwrap();
    assert_eq!(setup.fetch(Some(&etag)).unwrap(), Fetched::NotModified);
    assert!(!setup.part().exists());
    assert_eq!(setup.sim.seen().last().unwrap().if_none_match.as_deref(), Some(etag.as_str()));
}

#[test]
fn a_new_object_is_taken_when_the_etag_no_longer_holds() {
    let setup = setup();
    setup.sim.put(ID, b"old");
    let Fetched::Downloaded { etag: old, .. } = setup.fetch(None).unwrap() else { panic!() };
    setup.sim.put(ID, b"new content");
    let Fetched::Downloaded { etag: new, size } = setup.fetch(Some(&old)).unwrap() else { panic!() };
    assert_ne!(old, new);
    assert_eq!((size, std::fs::read(setup.part()).unwrap()), (11, b"new content".to_vec()));
}

#[test]
fn an_object_of_several_ranges_is_read_with_if_match_and_arrives_whole() {
    let setup = setup();
    let object = bytes_of(9 * 1024 * 1024 + 123);
    setup.sim.put(ID, &object);
    let Fetched::Downloaded { etag, size } = setup.fetch(None).unwrap() else { panic!() };
    assert_eq!(size, object.len() as u64);
    assert!(std::fs::read(setup.part()).unwrap() == object, "the file is the object");
    let seen = setup.sim.seen();
    assert_eq!(seen.len(), 3);
    assert_eq!((seen[0].if_match.as_deref(), seen[1].if_match.as_deref(), seen[2].if_match.as_deref()), (None, Some(etag.as_str()), Some(etag.as_str())));
    assert_eq!(seen[2].range.as_deref(), Some("bytes=8388608-9437306"));
    assert!(seen.iter().all(|request| request.status == 206));
}

#[test]
fn an_object_that_changes_while_it_is_read_is_not_taken() {
    let setup = setup();
    setup.sim.put(ID, &bytes_of(9 * 1024 * 1024));
    setup.sim.change_after(ID, 1, &bytes_of(9 * 1024 * 1024 + 1));
    assert_eq!(setup.fetch(None).unwrap(), Fetched::Changed);
    assert_eq!(setup.sim.count(412), 1);
}

#[test]
fn a_link_that_is_gone_is_said_to_be_gone() {
    let setup = setup();
    assert!(matches!(setup.fetch(None).unwrap(), Fetched::Gone(404, _)), "an id the server does not hold");
    setup.sim.put(ID, b"x");
    setup.sim.fault(ID, Fault::Status(410));
    assert!(matches!(setup.fetch(None).unwrap(), Fetched::Gone(410, _)));
}

#[test]
fn the_statuses_that_end_the_look_are_failures_with_the_code_and_the_exit_that_say_what_to_do() {
    let setup = setup();
    setup.sim.put(ID, b"x");
    for (status, code, exit) in [(403, "link-denied", 77), (401, "link-denied", 77), (302, "link-redirect", 2), (301, "link-redirect", 2), (429, "link-busy", 75), (500, "link-busy", 75), (503, "link-busy", 75), (418, "link-status", 1), (200 + 100, "link-redirect", 2)] {
        setup.sim.fault(ID, if status == 302 { Fault::Redirect } else { Fault::Status(status) });
        let failure = setup.fetch(None).unwrap_err();
        assert_eq!((failure.code.as_str(), failure.exit), (code, exit), "{status}: {}", failure.message);
        assert!(failure.message.contains("sim.test"), "{}", failure.message);
    }
    assert!(!setup.part().exists());
}

#[test]
fn the_words_of_a_refusing_server_are_shown_cleaned_and_capped() {
    let setup = setup();
    setup.sim.put(ID, b"x");
    setup.sim.fault(ID, Fault::StatusText(403, "This link is not for you yet.\n\u{1b}[31m  Ask the owner.".to_string()));
    let failure = setup.fetch(None).unwrap_err();
    assert_eq!((failure.code.as_str(), failure.exit), ("link-denied", 77));
    assert!(failure.message.contains("The server says: \"This link is not for you yet. [31m Ask the owner.\""), "{}", failure.message);
    setup.sim.fault(ID, Fault::StatusText(410, "paused by the owner".to_string()));
    assert_eq!(setup.fetch(None).unwrap(), Fetched::Gone(410, "paused by the owner".to_string()));
    setup.sim.fault(ID, Fault::Status(403));
    assert!(!setup.fetch(None).unwrap_err().message.contains("The server says"), "no words, no sentence about them");
    let long = HttpReply { status: 403, headers: Vec::new(), body: "word ".repeat(5000).into_bytes() };
    let said = server_text(&long);
    assert!(!said.is_empty() && said.len() <= SERVER_TEXT_MAX && said.starts_with("word word"), "{said:?}");
    let binary = HttpReply { status: 403, headers: Vec::new(), body: vec![0, 1, 2, 0xff, 0xfe, 10, 13] };
    assert!(!server_text(&binary).chars().any(char::is_control));
    // A right-to-left override and an escape sequence of the body never reach the status line.
    let turned = HttpReply { status: 403, headers: Vec::new(), body: "paid \u{202e}drowssap\u{202c}\n\u{1b}]0;title\u{7}done".as_bytes().to_vec() };
    let shown = server_text(&turned);
    assert_eq!(shown, "paid drowssap ]0;title done");
    assert!(!shown.chars().any(|c| c.is_control() || azlin_sdt::text::is_format_mark(c)));
}

#[test]
fn a_redirect_is_never_followed_and_the_message_says_so() {
    let setup = setup();
    setup.sim.put(ID, b"x");
    setup.sim.fault(ID, Fault::Redirect);
    let failure = setup.fetch(None).unwrap_err();
    assert!(failure.message.contains("never followed"), "{}", failure.message);
    assert_eq!(setup.sim.count(302), 1, "one request only");
}

#[test]
fn an_etag_that_is_missing_weak_or_odd_is_refused() {
    let setup = setup();
    setup.sim.put(ID, b"x");
    setup.sim.fault(ID, Fault::NoEtag);
    assert!(setup.fetch(None).unwrap_err().message.contains("sent no ETag"));
    setup.sim.fault(ID, Fault::WeakEtag);
    assert!(setup.fetch(None).unwrap_err().message.contains("weak"));
    struct Odd(String);
    impl Transport for Odd {
        fn send(&self, _call: &HttpCall) -> Result<HttpReply, String> {
            Ok(HttpReply { status: 200, headers: vec![("ETag".to_string(), self.0.clone())], body: b"x".to_vec() })
        }
    }
    for etag in ["", "\"a\nb\"", &format!("\"{}\"", "x".repeat(ETAG_MAX))] {
        let failure = LinkFetch { transport: &Odd(etag.to_string()), link: &link(), limits: &setup.limits }.fetch(None, &setup.part()).unwrap_err();
        assert_eq!(failure.code, "link-etag", "{etag:?}");
    }
}

#[test]
fn a_server_that_ignores_range_serves_a_small_object_whole_and_a_big_one_fails_at_the_cap() {
    let setup = setup();
    setup.sim.put(ID, b"small");
    setup.sim.fault(ID, Fault::IgnoreRange);
    assert!(matches!(setup.fetch(None).unwrap(), Fetched::Downloaded { size: 5, .. }));
    setup.sim.put(ID, &bytes_of(5 * 1024 * 1024));
    let failure = setup.fetch(None).unwrap_err();
    assert_eq!((failure.code.as_str(), failure.exit), ("link-unreachable", 75), "{}", failure.message);
}

#[test]
fn a_range_answer_that_does_not_match_the_request_is_refused() {
    let setup = setup();
    setup.sim.put(ID, b"0123456789");
    setup.sim.fault(ID, Fault::BadRange);
    let failure = setup.fetch(None).unwrap_err();
    assert_eq!(failure.code, "link-range", "{}", failure.message);
}

#[test]
fn an_object_over_the_cap_is_said_to_be_too_big_and_nothing_is_written() {
    let mut setup = setup();
    setup.limits.sdt.container_bytes = 1000;
    setup.sim.put(ID, &bytes_of(1001));
    assert!(matches!(setup.fetch(None).unwrap(), Fetched::TooBig { size: 1001, .. }));
    assert!(!setup.part().exists());
    setup.sim.put(ID, &bytes_of(1000));
    assert!(matches!(setup.fetch(None).unwrap(), Fetched::Downloaded { size: 1000, .. }));
}

#[test]
fn a_link_that_cannot_be_reached_is_a_try_later_failure() {
    struct Down;
    impl Transport for Down {
        fn send(&self, _call: &HttpCall) -> Result<HttpReply, String> {
            Err("connection refused".to_string())
        }
    }
    let setup = setup();
    let failure = LinkFetch { transport: &Down, link: &link(), limits: &setup.limits }.fetch(None, &setup.part()).unwrap_err();
    assert_eq!((failure.code.as_str(), failure.exit), ("link-unreachable", 75));
    assert!(failure.message.contains("connection refused") && failure.message.contains("sim.test"), "{}", failure.message);
}

#[test]
fn what_the_proxy_sends_is_what_the_endpoint_lines_say() {
    struct Echo(std::sync::Mutex<Vec<HttpCall>>);
    impl Transport for Echo {
        fn send(&self, call: &HttpCall) -> Result<HttpReply, String> {
            self.0.lock().unwrap().push(call.clone());
            Ok(HttpReply { status: 404, headers: Vec::new(), body: Vec::new() })
        }
    }
    let setup = setup();
    let echo = Echo(std::sync::Mutex::new(Vec::new()));
    LinkFetch { transport: &echo, link: &link(), limits: &setup.limits }.fetch(Some("\"tag\""), &setup.part()).unwrap();
    let calls = echo.0.lock().unwrap();
    let call = &calls[0];
    assert_eq!((call.method, call.url.as_str()), (Method::Get, "https://sim.test/l/abcdefghijkl"));
    assert!(call.body.is_empty());
    let header = |name: &str| call.headers.iter().find(|(key, _)| key == name).map(|(_, value)| value.as_str());
    assert_eq!(header("If-None-Match"), Some("\"tag\""));
    assert_eq!(header("Range"), Some("bytes=0-4194303"));
    assert_eq!(header("Accept-Encoding"), Some("identity"));
    assert!(header("User-Agent").unwrap().starts_with("azproxy/"));
    assert!(call.headers.iter().all(|(key, _)| !key.eq_ignore_ascii_case("authorization") && !key.eq_ignore_ascii_case("cookie")), "no credential of any kind");
}

#[cfg(unix)]
#[test]
fn the_part_file_of_a_fetch_is_0600_in_a_folder_of_0700_under_umask_002() {
    use azul_storage::testing::{mode_bits, under_umask_002};

    under_umask_002(
        module_path!(),
        "the_part_file_of_a_fetch_is_0600_in_a_folder_of_0700_under_umask_002",
        |base| {
            let sim = LinkSim::new();
            sim.put(ID, b"a small page");
            let part = base.join("incoming").join("download.part");
            LinkFetch { transport: &*sim, link: &link(), limits: &Limits::default() }.fetch(None, &part).unwrap();
            assert_eq!(mode_bits(&part), 0o600, "the part file");
            assert_eq!(mode_bits(part.parent().unwrap()), 0o700, "the folder of the part file");
        },
    );
}
