use std::{
    io::Cursor,
    sync::{atomic::Ordering, Arc},
    thread,
    time::Instant,
};

use super::*;
use crate::{
    http::Request,
    limits::Limits,
    testkit::{pauses, plan, plan_with_toml, rig, runner, test_limits, Rig},
};

/// A runner with one live version of the fake app, ready.
fn live(rig: &Rig, limits_toml: &str) -> Arc<Runner> {
    let runner = runner(rig);
    runner.add(plan(rig, 1, limits_toml, "")).unwrap();
    wait_live(&runner, "blog.test");
    runner
}

/// Version 1 of `site` answers its visitors.
fn wait_live(runner: &Runner, site: &str) {
    runner.lookup(site, Some(1)).unwrap().wait_ready(Duration::from_secs(30)).unwrap();
    for _ in 0..200 {
        if runner.lookup(site, None).is_ok() {
            return;
        }
        thread::sleep(Duration::from_millis(25));
    }
    panic!("version 1 of {site} did not become live");
}

fn request(method: &str, target: &str, headers: &[(&str, &str)]) -> Request {
    let mut all: Vec<(String, String)> = vec![("X-Azrun-Site".to_string(), "blog.test".to_string()), (crate::bridge::PAUSE.to_string(), "30".to_string())];
    all.extend(headers.iter().map(|(name, value)| ((*name).to_string(), (*value).to_string())));
    Request { method: method.to_string(), target: target.to_string(), version: "HTTP/1.1".to_string(), headers: all }
}

#[test]
fn the_runner_waits_for_a_body_as_long_as_the_proxy_says_and_its_own_time_counts_only_when_the_proxy_says_none() {
    let of = |said: Option<&str>| Request { headers: said.map(|seconds| (crate::bridge::PAUSE.to_string(), seconds.to_string())).into_iter().collect(), ..request("POST", "/echo", &[]) };
    // What the proxy says, the time of the runner, and whether an upload that stops for 45 seconds arrives whole.
    for (said, own, whole) in [(Some("30"), 60, false), (Some("60"), 30, true), (None, 30, false), (None, 60, true), (Some("soon"), 60, true)] {
        let (mut visitor, clock) = pauses(&[0, 45, 0]);
        let came = http::copy_fixed(&mut body_of(&of(said), &mut visitor, Duration::from_secs(own), clock), 30, &mut Vec::new());
        assert_eq!((came.is_ok(), came.is_err_and(|error| error.is_timeout())), (whole, !whole), "{said:?}, {own}");
    }
}

/// During an update the runner is new for a moment and the proxy is not: an upload of that moment goes through.
#[test]
fn an_upload_from_an_older_proxy_goes_through_and_the_log_says_whose_time_counted() {
    let rig = rig(test_limits());
    let runner = live(&rig, "memory_mb = 64");
    let told = |runner: &Runner| runner.lookup("blog.test", None).unwrap().logs().tail(50).iter().filter(|line| line.contains(crate::bridge::PAUSE)).count();
    let (head, _, _) = visit(&runner, &request("POST", "/echo", &[("Content-Length", "3")]), b"abc");
    assert_eq!((status_of(&head), told(&runner)), (200, 0), "a proxy of today says it");
    let older = |length: &[(&str, &str)]| {
        let mut request = request("POST", "/echo", length);
        request.headers.retain(|(name, _)| name != crate::bridge::PAUSE);
        request
    };
    let (head, body, _) = visit(&runner, &older(&[("Content-Length", "3")]), b"abc");
    assert!(status_of(&head) == 200 && body.ends_with(b"abc"), "{head}");
    assert_eq!(told(&runner), 1);
    let (head, _, _) = visit(&runner, &older(&[]), b"");
    assert_eq!((status_of(&head), told(&runner)), (200, 1), "a request without a body has no pause to speak of");
    runner.shutdown();
}

/// Serves a request whose body is `body`; returns the head, the body of the answer and whether the request body was read.
fn visit(runner: &Runner, request: &Request, body: &[u8]) -> (String, Vec<u8>, bool) {
    let mut out = Vec::new();
    let consumed = serve(runner, request, &mut Cursor::new(body.to_vec()), &mut out);
    let at = out.windows(4).position(|window| window == b"\r\n\r\n").map_or(out.len(), |at| at + 4);
    (String::from_utf8_lossy(&out[..at]).into_owned(), out[at..].to_vec(), consumed)
}

fn status_of(head: &str) -> u16 {
    head.split_whitespace().nth(1).and_then(|code| code.parse().ok()).unwrap_or(0)
}

const FILES_ROUTE: &str = "[[routes.static]]\nprefix = \"/files/\"\nfrom = \"mount:db\"\n";

/// A runner with one live version whose site reads `/files/` from its persistent folder `db`.
fn live_with_files(rig: &Rig) -> Arc<Runner> {
    live_with_plan(rig, plan_with_toml(rig, 1, "memory_mb = 64", FILES_ROUTE))
}

fn live_with_plan(rig: &Rig, plan: crate::plan::Plan) -> Arc<Runner> {
    let runner = runner(rig);
    runner.add(plan).unwrap();
    wait_live(&runner, "blog.test");
    runner
}

fn files_folder(rig: &Rig) -> PathBuf {
    rig.ctx.home.join("mounts").join("blog.test").join("db")
}

fn header_of<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.lines().find_map(|line| line.strip_prefix(name).and_then(|rest| rest.strip_prefix(": ")))
}

#[test]
fn a_file_of_a_mount_route_is_answered_by_the_runner_and_the_app_is_not_asked() {
    let rig = rig(test_limits());
    let runner = live_with_files(&rig);
    std::fs::create_dir_all(files_folder(&rig).join("2026/12")).unwrap();
    std::fs::write(files_folder(&rig).join("2026/12/pic.png"), b"png-bytes").unwrap();
    std::fs::write(files_folder(&rig).join("two words.txt"), b"plain").unwrap();
    let (head, body, consumed) = visit(&runner, &request("GET", "/files/2026/12/pic.png?v=3", &[("Host", "blog.test")]), b"");
    assert_eq!(status_of(&head), 200, "{head}");
    assert!(consumed);
    assert_eq!(body, b"png-bytes", "the bytes of the file, not the echo of the app");
    assert_eq!((header_of(&head, "Content-Type"), header_of(&head, "Content-Length"), header_of(&head, "X-Content-Type-Options")), (Some("image/png"), Some("9"), Some("nosniff")), "{head}");
    let (head, body, _) = visit(&runner, &request("HEAD", "/files/2026/12/pic.png", &[]), b"");
    assert_eq!((status_of(&head), header_of(&head, "Content-Length")), (200, Some("9")), "{head}");
    assert!(body.is_empty(), "a HEAD has no body");
    let (head, body, _) = visit(&runner, &request("GET", "/files/two%20words.txt", &[]), b"");
    assert!(status_of(&head) == 200 && body == b"plain" && header_of(&head, "Content-Type") == Some("text/plain; charset=utf-8"), "{head}");
    runner.shutdown();
}

/// `preview = "ro"`: the visitor of a preview sees the pictures of the live site, and the app of the preview is not given their folder, so it
/// cannot delete them.
#[test]
fn a_preview_shows_the_live_files_that_its_app_cannot_reach() {
    let rig = rig(test_limits());
    let runner = live_with_files(&rig);
    std::fs::write(files_folder(&rig).join("old.png"), b"live").unwrap();
    std::fs::write(files_folder(&rig).join("both.png"), b"live").unwrap();
    let mut plan = plan_with_toml(&rig, 2, "memory_mb = 64", FILES_ROUTE);
    plan.mode = crate::plan::Mode::Preview;
    for mount in &mut plan.run.mounts {
        if let azlin_sdt::sitemeta_run::MountSource::Persist { preview, .. } = &mut mount.source {
            *preview = azlin_sdt::sitemeta_run::PreviewMode::ReadOnly;
        }
    }
    runner.add(plan).unwrap();
    let preview = runner.lookup("blog.test", Some(2)).unwrap();
    preview.wait_ready(Duration::from_secs(30)).unwrap();
    let own = preview.mounts().iter().find(|mount| mount.persist.is_some()).unwrap().host.clone();
    assert_ne!(own, files_folder(&rig));
    std::fs::write(own.join("both.png"), b"preview").unwrap();
    std::fs::write(own.join("new.png"), b"preview").unwrap();
    let ask = |target: &str, version: &str| visit(&runner, &request("GET", target, &[("X-Azrun-Version", version)]), b"");
    for (target, version, wanted) in [("/files/old.png", "2", "live"), ("/files/both.png", "2", "preview"), ("/files/new.png", "2", "preview"), ("/files/both.png", "1", "live")] {
        let (head, body, _) = ask(target, version);
        assert!(status_of(&head) == 200 && body == wanted.as_bytes(), "{target} of {version}: {head} {}", String::from_utf8_lossy(&body));
    }
    let (head, body, _) = ask("/files/new.png", "1");
    assert!(status_of(&head) == 404 && body == b"no such path", "what a preview writes is not on the live site: {head}");
    runner.shutdown();
}

#[test]
fn a_file_has_an_etag_and_a_visitor_that_has_it_gets_a_304() {
    let rig = rig(test_limits());
    let runner = live_with_files(&rig);
    std::fs::write(files_folder(&rig).join("a.png"), b"abc").unwrap();
    let (head, _, _) = visit(&runner, &request("GET", "/files/a.png", &[]), b"");
    let tag = header_of(&head, "ETag").unwrap_or_default().to_string();
    assert!(tag.starts_with("W/\"") && tag.ends_with('"'), "{head}");
    assert_eq!(header_of(&head, FILE_HEADER), Some("folder"), "the proxy knows by it that the app was not asked");
    let (head, body, _) = visit(&runner, &request("GET", "/files/a.png", &[("If-None-Match", &tag)]), b"");
    assert_eq!(status_of(&head), 304, "{head}");
    assert!(body.is_empty() && header_of(&head, "Content-Length").is_none() && header_of(&head, "ETag") == Some(tag.as_str()), "{head}");
    let (head, _, _) = visit(&runner, &request("GET", "/files/a.png", &[("If-None-Match", "W/\"other\", *")]), b"");
    assert_eq!(status_of(&head), 304, "a list with * matches: {head}");
    let (head, body, _) = visit(&runner, &request("GET", "/files/a.png", &[("If-None-Match", "W/\"other\"")]), b"");
    assert!(status_of(&head) == 200 && body == b"abc", "{head}");
    runner.shutdown();
}

#[test]
fn a_picture_goes_out_in_the_form_that_the_browser_names_unless_it_is_of_another_picture() {
    let rig = rig(test_limits());
    let runner = live_with_files(&rig);
    let folder = files_folder(&rig);
    for (name, bytes) in [("2026/a.jpg", "the jpeg"), (".azl-pic/webp/2026/a.jpg", "webp"), ("b.png", "png"), (".azl-pic/webp/b.png", "larger"), ("c.jpg", "a new picture"), (".azl-pic/webp/c.jpg", "old"), ("e.jpg", "put back from a backup"), (".azl-pic/webp/e.jpg", "newer"), ("d.pdf", "pages of text"), (".azl-pic/webp/d.pdf", "pdf")] {
        std::fs::create_dir_all(folder.join(name).parent().unwrap()).unwrap();
        std::fs::write(folder.join(name), bytes).unwrap();
    }
    for (name, secs) in [("2026/a.jpg", 9), (".azl-pic/webp/2026/a.jpg", 9), ("b.png", 9), (".azl-pic/webp/b.png", 9), ("c.jpg", 9), (".azl-pic/webp/c.jpg", 1), ("e.jpg", 1), (".azl-pic/webp/e.jpg", 9)] {
        std::fs::File::options().write(true).open(folder.join(name)).unwrap().set_modified(std::time::UNIX_EPOCH + Duration::from_secs(secs)).unwrap();
    }
    let known = "image/avif,image/webp,*/*;q=0.8";
    let ask = |target: &str, accept: &str| visit(&runner, &request("GET", target, &[("Accept", accept)]), b"");
    for (target, accept, kind, wanted, vary) in [
        ("/files/2026/a.jpg", known, "image/webp", "webp", Some("Accept")),
        ("/files/2026/a.jpg", "image/*,*/*", "image/jpeg", "the jpeg", Some("Accept")),
        ("/files/b.png", known, "image/png", "png", Some("Accept")),
        ("/files/c.jpg", known, "image/jpeg", "a new picture", Some("Accept")),
        ("/files/e.jpg", known, "image/jpeg", "put back from a backup", Some("Accept")),
        ("/files/2026/a.jpg", "text/html,image/webp,*/*;q=0.8", "image/jpeg", "the jpeg", Some("Accept")),
        ("/files/d.pdf", known, "application/pdf", "pages of text", None),
    ] {
        let (head, body, _) = ask(target, accept);
        assert!(status_of(&head) == 200 && body == wanted.as_bytes(), "{target} for {accept}: {head} {}", String::from_utf8_lossy(&body));
        assert_eq!((header_of(&head, "Content-Type"), header_of(&head, "Vary")), (Some(kind), vary), "{target}: {head}");
    }
    let tag = |accept: &str| header_of(&ask("/files/2026/a.jpg", accept).0, "ETag").unwrap_or_default().to_string();
    assert_ne!(tag(known), tag("*/*"), "each form has a tag of its own");
    let (head, body, _) = ask("/files/.azl-pic/webp/2026/a.jpg", known);
    assert!(status_of(&head) == 404 && body == b"no such path", "the folder of the forms has no address: {head}");
    runner.shutdown();
}

#[test]
fn what_the_runner_will_not_serve_goes_to_the_app_as_it_came() {
    let rig = rig(test_limits());
    let runner = live_with_files(&rig);
    let folder = files_folder(&rig);
    std::fs::create_dir_all(folder.join("dir")).unwrap();
    std::fs::write(folder.join(".hidden"), b"h").unwrap();
    std::fs::write(folder.join("run.php"), b"<?php").unwrap();
    std::fs::write(folder.join("shell.phtml"), b"<?php").unwrap();
    std::fs::write(rig.scratch.path().join("outside.txt"), b"outside").unwrap();
    std::os::unix::fs::symlink(rig.scratch.path().join("outside.txt"), folder.join("link.txt")).unwrap();
    for target in ["/files/missing.png", "/files/dir", "/files/dir/", "/files/", "/files/.hidden", "/files/run.php", "/files/shell.PHTML", "/files/../outside.txt", "/files/%2e%2e/outside.txt", "/files/a/../../outside.txt", "/files//run.txt", "/files/link.txt", "/files/a%00b", "/files/bad%zz", "/file/a.png"] {
        let (head, body, _) = visit(&runner, &request("GET", target, &[]), b"");
        assert!(status_of(&head) == 404 && body == b"no such path", "{target} went to the app, which has no such path: {head} {}", String::from_utf8_lossy(&body));
    }
    runner.shutdown();
}

/// A picture that was sent to another server a moment ago: the app here knows nothing of it either.
#[test]
fn a_file_that_every_server_has_and_this_one_not_yet_is_left_to_another_server() {
    let rig = rig(test_limits());
    let mut plan = plan_with_toml(&rig, 1, "memory_mb = 64", FILES_ROUTE);
    for mount in &mut plan.run.mounts {
        if let azlin_sdt::sitemeta_run::MountSource::Persist { everywhere, exclusive, .. } = &mut mount.source {
            (*everywhere, *exclusive) = (true, false);
        }
    }
    let runner = live_with_plan(&rig, plan);
    std::fs::write(files_folder(&rig).join("here.png"), b"abc").unwrap();
    let ask = |target: &str| visit(&runner, &request("GET", target, &[]), b"");
    assert!(ask("/files/here.png").1 == b"abc");
    let (head, _, _) = ask("/files/2026/12/new.png");
    assert!(status_of(&head) == 404 && header_of(&head, REFUSAL_HEADER) == Some("started"), "the mark lets the proxy ask the next server: {head}");
    for target in ["/files/", "/files/dir/", "/files/run.php", "/other.png"] {
        let (head, body, _) = ask(target);
        assert!(body == b"no such path" && header_of(&head, REFUSAL_HEADER).is_none(), "{target} is for the app: {head}");
    }
    runner.shutdown();
}

#[test]
fn a_method_other_than_get_or_head_to_a_mount_route_goes_to_the_app() {
    let rig = rig(test_limits());
    let runner = live_with_files(&rig);
    std::fs::write(files_folder(&rig).join("a.png"), b"abc").unwrap();
    for method in ["POST", "PUT", "DELETE"] {
        let (head, body, _) = visit(&runner, &request(method, "/files/a.png", &[]), b"");
        assert!(status_of(&head) == 404 && body == b"no such path", "{method} went to the app: {head}");
    }
    runner.shutdown();
}

#[test]
fn the_type_of_a_file_comes_from_its_name_and_an_active_type_is_sent_as_bytes() {
    let rig = rig(test_limits());
    let runner = live_with_files(&rig);
    for (name, wanted) in [("a.JPG", "image/jpeg"), ("a.webp", "image/webp"), ("a.pdf", "application/pdf"), ("a.mp4", "video/mp4"), ("a.css", "text/css; charset=utf-8"), ("a.html", "application/octet-stream"), ("a.svg", "application/octet-stream"), ("a.js", "application/octet-stream"), ("a.xml", "application/octet-stream"), ("noext", "application/octet-stream")] {
        std::fs::write(files_folder(&rig).join(name), b"x").unwrap();
        let (head, _, _) = visit(&runner, &request("GET", &format!("/files/{name}"), &[]), b"");
        assert_eq!(header_of(&head, "Content-Type"), Some(wanted), "{name}: {head}");
    }
    runner.shutdown();
}

#[test]
fn a_file_of_a_mount_route_is_answered_in_the_log_of_the_site() {
    let rig = rig(test_limits());
    let runner = live_with_files(&rig);
    std::fs::write(files_folder(&rig).join("a.png"), b"abc").unwrap();
    visit(&runner, &request("GET", "/files/a.png?secret=1", &[("X-Request-Id", "log-check-1")]), b"");
    let instance = runner.lookup("blog.test", None).unwrap();
    let lines = instance.logs().tail(50).join("\n");
    assert!(lines.contains("log-check-1 GET /files/a.png 200") && lines.contains("3B v1") && lines.contains("mount file") && !lines.contains("secret=1"), "{lines}");
    runner.shutdown();
}

#[test]
fn a_get_reaches_the_app_with_the_headers_an_app_behind_a_proxy_needs() {
    let rig = rig(test_limits());
    let runner = live(&rig, "memory_mb = 64");
    let get = request("GET", "/echo?x=1", &[("Host", "blog.test"), ("Cookie", "a=b"), ("X-Forwarded-For", "203.0.113.9"), ("X-Forwarded-Proto", "https"), ("Connection", "keep-alive"), ("Upgrade", "websocket"), ("X-Azrun-Version", "1")]);
    let (head, body, consumed) = visit(&runner, &get, b"");
    let text = String::from_utf8(body).unwrap();
    assert_eq!(status_of(&head), 200, "{head}");
    assert!(consumed);
    assert!(text.starts_with("GET /echo?x=1\n"), "{text}");
    for wanted in ["Host: blog.test", "Cookie: a=b", "X-Forwarded-For: 203.0.113.9", "X-Forwarded-Proto: https", "X-Forwarded-Host: blog.test", "Connection: close"] {
        assert!(text.lines().any(|line| line == wanted), "{wanted} is sent: {text}");
    }
    assert!(text.lines().any(|line| line.starts_with("X-Request-Id: ") && line.len() == "X-Request-Id: ".len() + 16), "{text}");
    for unwanted in ["X-Azrun", "Upgrade", "keep-alive", "Content-Length"] {
        assert!(!text.contains(unwanted), "{unwanted} stays behind: {text}");
    }
    runner.shutdown();
}

#[test]
fn a_request_without_forwarded_headers_gets_the_host_of_the_site_and_plain_http() {
    let rig = rig(test_limits());
    let runner = live(&rig, "memory_mb = 64");
    let (_, body, _) = visit(&runner, &request("GET", "/echo", &[("X-Request-Id", "from-the-proxy_1.2")]), b"");
    let text = String::from_utf8(body).unwrap();
    for wanted in ["Host: blog.test", "X-Forwarded-Proto: http", "X-Forwarded-Host: blog.test", "X-Request-Id: from-the-proxy_1.2"] {
        assert!(text.lines().any(|line| line == wanted), "{wanted}: {text}");
    }
    let (_, body, _) = visit(&runner, &request("GET", "/echo", &[("X-Request-Id", "no good id!")]), b"");
    let text = String::from_utf8(body).unwrap();
    assert!(!text.contains("no good id"), "an id with a space is replaced: {text}");
    runner.shutdown();
}

#[test]
fn a_post_body_arrives_whole_with_its_length_whether_it_was_sent_with_a_length_or_in_chunks() {
    let rig = rig(test_limits());
    let runner = live(&rig, "memory_mb = 64");
    let (head, body, consumed) = visit(&runner, &request("POST", "/echo", &[("Content-Length", "11"), ("Content-Type", "text/plain")]), b"hello world");
    let text = String::from_utf8(body).unwrap();
    assert!(status_of(&head) == 200 && consumed, "{head}");
    assert!(text.starts_with("POST /echo\n") && text.ends_with("\n\nhello world"), "{text}");
    assert!(text.lines().any(|line| line == "Content-Length: 11"), "{text}");
    let (_, body, _) = visit(&runner, &request("POST", "/echo", &[("Transfer-Encoding", "chunked")]), b"5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n");
    let text = String::from_utf8(body).unwrap();
    assert!(text.ends_with("\n\nhello world") && text.lines().any(|line| line == "Content-Length: 11") && !text.contains("chunked"), "{text}");
    let (_, body, _) = visit(&runner, &request("POST", "/echo", &[]), b"");
    assert!(String::from_utf8(body).unwrap().lines().any(|line| line == "Content-Length: 0"), "a POST always has a length");
    runner.shutdown();
}

#[test]
fn a_body_over_one_megabyte_is_kept_in_a_file_of_the_runner_that_is_gone_afterwards() {
    let rig = rig(test_limits());
    let runner = live(&rig, "memory_mb = 64");
    let big = vec![b'z'; 3 * 1024 * 1024 + 17];
    let length = big.len().to_string();
    let (head, body, _) = visit(&runner, &request("POST", "/echo", &[("Content-Length", &length)]), &big);
    assert_eq!(status_of(&head), 200, "{head}");
    assert!(body.ends_with(&big), "the app got all {} bytes", big.len());
    let left: Vec<_> = std::fs::read_dir(rig.ctx.home.join("spool")).map(|read| read.flatten().collect()).unwrap_or_default();
    assert!(left.is_empty(), "the spool is empty after the request: {left:?}");
    runner.shutdown();
}

/// Many visitors send large bodies at the same moment, and none of them is answered yet. They take what bodies may take of the disk and no more, and
/// a body that stays in memory comes through all the time.
#[test]
fn a_body_that_the_disk_has_no_place_for_gets_a_507_and_leaves_nothing_there() {
    const MIB: u64 = 1024 * 1024;
    let big = vec![b'z'; 2 * MIB as usize + 5];
    let post = request("POST", "/echo", &[("Content-Length", &big.len().to_string())]);
    let small = request("POST", "/echo", &[("Content-Length", "3")]);
    let of_a_site = Limits { spool_bytes_of_a_site: 5 * MIB, ..test_limits() };
    let of_all = Limits { spool_bytes: 5 * MIB, ..test_limits() };
    for (limits, says) in [(of_a_site, "one site gets"), (of_all, "there is for them")] {
        let rig = rig(limits);
        let runner = live(&rig, "memory_mb = 64, body_mb = 4");
        let instance = runner.lookup("blog.test", None).unwrap();
        assert_eq!(status_of(&visit(&runner, &post, &big).0), 200);
        let mut other = instance.bodies().space(&rig.ctx.on_disk, rig.ctx.limits.bodies_on_disk(4 * MIB));
        other.up_to(3 * MIB, rig.scratch.path()).unwrap();
        let (head, body, consumed) = visit(&runner, &post, &big);
        let text = String::from_utf8_lossy(&body).into_owned();
        assert!(status_of(&head) == 507 && head.contains("Retry-After: 30\r\n") && text.contains(says) && !consumed, "{head} {text}");
        assert_eq!(status_of(&visit(&runner, &small, b"abc").0), 200, "a small body needs no disk");
        drop(other);
        assert_eq!(status_of(&visit(&runner, &post, &big).0), 200, "the space is free again");
        runner.shutdown();
    }
    let rig = rig(Limits { stay_free_bytes: u64::MAX, ..test_limits() });
    let runner = live(&rig, "memory_mb = 64");
    let (head, body, _) = visit(&runner, &post, &big);
    let text = String::from_utf8_lossy(&body).into_owned();
    assert!(status_of(&head) == 507 && text.contains("nearly full"), "{head} {text}");
    assert_eq!(status_of(&visit(&runner, &small, b"abc").0), 200);
    assert_eq!(std::fs::read_dir(rig.ctx.home.join("spool")).unwrap().count(), 0);
    runner.shutdown();
}

/// The runner may end in the middle of an upload. The file has no name while it is written, so the system takes it away then.
#[test]
fn the_file_of_a_body_has_no_name_while_it_is_written() {
    let rig = rig(test_limits());
    let space = Arc::new(crate::bodies::Bodies::default()).space(&rig.ctx.on_disk, rig.ctx.limits.bodies_on_disk(1 << 20));
    let spool = rig.scratch.path().join("spool");
    let mut body = Spool::new(spool.clone(), 4, "one".to_string(), space);
    std::io::Write::write_all(&mut body, b"abc").unwrap();
    assert!(!spool.exists(), "it is in memory");
    std::io::Write::write_all(&mut body, b"defgh").unwrap();
    assert!(body.file.is_some() && std::fs::read_dir(&spool).unwrap().count() == 0);
    let mut out = Vec::new();
    body.send(&mut out).unwrap();
    assert_eq!((out.as_slice(), body.length), (b"abcdefgh".as_slice(), 8));
}

#[test]
fn a_body_over_the_limit_of_the_site_is_refused_with_413_before_it_is_read() {
    let rig = rig(test_limits());
    let runner = live(&rig, "memory_mb = 64, body_mb = 1");
    let (head, body, consumed) = visit(&runner, &request("POST", "/echo", &[("Content-Length", "2097152")]), b"");
    assert_eq!(status_of(&head), 413, "{head}");
    assert!(String::from_utf8_lossy(&body).contains("over 1 MiB"), "{}", String::from_utf8_lossy(&body));
    assert!(!consumed, "the body was not read");
    let chunks = format!("{:x}\r\n{}\r\n0\r\n\r\n", 2 * 1024 * 1024, "a".repeat(2 * 1024 * 1024));
    let (head, _, _) = visit(&runner, &request("POST", "/echo", &[("Transfer-Encoding", "chunked")]), chunks.as_bytes());
    assert_eq!(status_of(&head), 413, "a chunked body is counted as it comes: {head}");
    let (head, body, _) = visit(&runner, &request("POST", "/echo", &[("Content-Length", "1048576"), ("Expect", "100-continue")]), &vec![b'q'; 1_048_576]);
    assert!(head == "HTTP/1.1 100 Continue\r\n\r\n" && body.starts_with(b"HTTP/1.1 200"), "{head}");
    let (head, _, _) = visit(&runner, &request("POST", "/echo", &[("Content-Length", "9999999"), ("Expect", "100-continue")]), b"");
    assert!(head.starts_with("HTTP/1.1 413"), "no 100 Continue for a body that will be refused: {head}");
    runner.shutdown();
}

#[test]
fn the_answer_loses_the_headers_that_name_the_software_and_keeps_every_cookie() {
    let rig = rig(test_limits());
    let runner = live(&rig, "memory_mb = 64");
    let (head, body, _) = visit(&runner, &request("GET", "/headers", &[]), b"");
    assert_eq!(body, b"headers");
    assert!(!head.to_ascii_lowercase().contains("x-powered-by") && !head.to_ascii_lowercase().contains("\r\nserver:"), "{head}");
    assert_eq!(head.matches("Set-Cookie: ").count(), 2, "{head}");
    assert!(head.contains("X-Kept: yes\r\n") && head.contains("Content-Length: 7\r\n"), "{head}");
    assert_eq!(head.matches("Connection: close").count(), 1, "{head}");
    runner.shutdown();
}

#[test]
fn bodies_end_by_their_length_or_with_the_connection_and_a_head_request_has_none() {
    let rig = rig(test_limits());
    let runner = live(&rig, "memory_mb = 64");
    let (head, body, _) = visit(&runner, &request("GET", "/big?n=100000", &[]), b"");
    assert!(head.contains("Content-Length: 100000\r\n") && body.len() == 100_000, "{head}");
    let (head, body, _) = visit(&runner, &request("GET", "/nolen?n=1000", &[]), b"");
    assert!(!head.contains("Content-Length") && head.contains("Transfer-Encoding: chunked\r\n"), "{head}");
    assert!(body.starts_with(b"3e8\r\nyyy") && body.ends_with(b"\r\n0\r\n\r\n"), "a body without a length goes in chunks, and the last one says that it is whole");
    let (head, body, _) = visit(&runner, &request("HEAD", "/big?n=10", &[]), b"");
    assert!(status_of(&head) == 200 && body.is_empty(), "{head}");
    runner.shutdown();
}

#[test]
fn an_app_that_does_not_answer_in_time_gives_504_and_is_restarted() {
    let rig = rig(test_limits());
    let runner = live(&rig, "memory_mb = 64, request_seconds = 1");
    let instance = runner.lookup("blog.test", None).unwrap();
    let began = Instant::now();
    let (head, body, _) = visit(&runner, &request("GET", "/hang", &[]), b"");
    assert_eq!(status_of(&head), 504, "{head}");
    assert!(head.contains("Retry-After: 30\r\n") && String::from_utf8_lossy(&body).contains("within 1 seconds"), "{head}");
    assert!(began.elapsed() < Duration::from_secs(10), "{:?}", began.elapsed());
    for _ in 0..400 {
        if instance.view()["restarts"].as_u64().unwrap_or(0) >= 1 && instance.state() == crate::instance::State::Ready {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert!(instance.view()["last_end"].as_str().unwrap().contains("a request ran over its time"), "{}", instance.view());
    let (head, _, _) = visit(&runner, &request("GET", "/ok", &[]), b"");
    assert_eq!(status_of(&head), 200, "the new process answers: {head}");
    runner.shutdown();
}

/// The process of the live version is another one than `pid` and is ready.
fn wait_for_another(instance: &crate::instance::Instance, pid: &serde_json::Value) {
    for _ in 0..400 {
        if instance.state() == crate::instance::State::Ready && instance.view()["pid"] != *pid {
            return;
        }
        thread::sleep(Duration::from_millis(25));
    }
    panic!("{}", instance.view());
}

/// `request_seconds` counts whatever the page does with them. (`set_time_limit` of PHP ends nothing where PHP has no clock of its own.)
#[test]
fn a_page_that_computes_writes_or_waits_for_ever_ends_and_the_next_visitor_is_served() {
    let rig = rig(Limits { start_wait_seconds: 30, ..test_limits() });
    let runner = live(&rig, "memory_mb = 64, request_seconds = 1");
    let instance = runner.lookup("blog.test", None).unwrap();
    for (target, wanted) in [("/computes", 504), ("/waits", 504), ("/writes", 200), ("/writes?whoever-reads", 200), ("/begins", 200)] {
        let (pid, began) = (instance.view()["pid"].clone(), Instant::now());
        let (head, body, _) = visit(&runner, &request("GET", target, &[]), b"");
        assert!(began.elapsed() >= Duration::from_secs(1) && began.elapsed() < Duration::from_secs(4), "{target}: {:?}", began.elapsed());
        assert_eq!(status_of(&head), wanted, "{target}: {head}");
        if wanted == 200 {
            assert!(!body.ends_with(b"0\r\n\r\n"), "{target}: the proxy sees that the answer is not whole");
        }
        wait_for_another(&instance, &pid);
        let (head, _, _) = visit(&runner, &request("GET", "/ok", &[(crate::bridge::PATIENT, "1")]), b"");
        assert_eq!(status_of(&head), 200, "after {target}: {head}");
    }
    runner.shutdown();
}

/// Before 2026-12-28 each of these counted as a failed start of the app: whoever opened a slow page five times in ten minutes closed the site, until
/// a person started it again.
#[test]
fn a_page_over_its_time_never_closes_the_app_however_often_it_is_opened() {
    let limits = test_limits();
    let often = limits.failed_starts + 2;
    let rig = rig(Limits { start_wait_seconds: 30, ..limits });
    let runner = live(&rig, "memory_mb = 64, request_seconds = 1");
    let instance = runner.lookup("blog.test", None).unwrap();
    for turn in 1..=often {
        let pid = instance.view()["pid"].clone();
        let (head, _, _) = visit(&runner, &request("GET", "/hang", &[(crate::bridge::PATIENT, "1")]), b"");
        assert_eq!(status_of(&head), 504, "{turn}: {head} {}", instance.view());
        wait_for_another(&instance, &pid);
    }
    let (head, _, _) = visit(&runner, &request("GET", "/ok", &[]), b"");
    assert_eq!(status_of(&head), 200, "{head}");
    runner.shutdown();
}

/// A page that ends the app is a fault of the app, and whoever has found it could close the site with five requests.
#[test]
fn a_page_that_ends_the_app_never_closes_it_however_often_it_is_opened() {
    let limits = test_limits();
    let often = limits.failed_starts + 2;
    let rig = rig(Limits { start_wait_seconds: 30, ..limits });
    let runner = live(&rig, "memory_mb = 64");
    let instance = runner.lookup("blog.test", None).unwrap();
    for _ in 1..=often {
        let pid = instance.view()["pid"].clone();
        visit(&runner, &request("GET", "/die", &[(crate::bridge::PATIENT, "1")]), b"");
        wait_for_another(&instance, &pid);
    }
    let (head, _, _) = visit(&runner, &request("GET", "/ok", &[(crate::bridge::PATIENT, "1")]), b"");
    assert_eq!(status_of(&head), 200, "{head} {}", instance.view());
    runner.shutdown();
}

/// A visitor who reads the first bytes of an answer and goes.
struct Leaves(usize);

impl Write for Leaves {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.0 = self.0.checked_sub(1).ok_or_else(|| io::Error::from(io::ErrorKind::BrokenPipe))?;
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_page_whose_visitor_has_gone_keeps_its_place_until_it_ends_or_its_time_is_over() {
    let [short, long] = [(), ()].map(|()| rig(Limits { start_wait_seconds: 30, ..test_limits() }));
    let leave = |runner: &Runner, target: &str, reads: usize| {
        let began = Instant::now();
        serve(runner, &request("GET", target, &[]), &mut Cursor::new(Vec::new()), &mut Leaves(reads));
        began.elapsed()
    };
    // the same app twice: a page may take three seconds in the one, and ten minutes in the other
    let (short, long) = (live(&short, "memory_mb = 64, request_seconds = 3"), live(&long, "memory_mb = 64, request_seconds = 600"));
    let instance = short.lookup("blog.test", None).unwrap();
    for reads in [0, 1, 2] {
        // It would hang for the next visitor, so it is ended first.
        let pid = instance.view()["pid"].clone();
        let took = leave(&short, "/begins", reads);
        assert!(took >= Duration::from_secs(3), "{reads}: {took:?}");
        wait_for_another(&instance, &pid);
        assert_eq!(status_of(&visit(&short, &request("GET", "/ok", &[]), b"").0), 200);
    }
    let instance = long.lookup("blog.test", None).unwrap();
    for reads in [0, 1, 2] {
        // This one notices by itself that nobody reads.
        let pid = instance.view()["pid"].clone();
        let took = leave(&long, "/writes", reads);
        assert!(took >= Duration::from_secs(1) && took < Duration::from_secs(120), "{reads}: {took:?}");
        // And one that comes to its end is waited for, and no longer.
        let took = leave(&long, "/nolen?n=100000", reads);
        assert!(took < Duration::from_secs(120), "{reads}: {took:?}");
        let (head, _, _) = visit(&long, &request("GET", "/ok", &[]), b"");
        assert!(status_of(&head) == 200 && instance.view()["pid"] == pid, "{head}: {}", instance.view());
    }
    short.shutdown();
    long.shutdown();
}

/// A visitor who reads 2.5 MB in a second.
struct ReadsSlowly(Vec<u8>);

impl Write for ReadsSlowly {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        thread::sleep(Duration::from_nanos(400 * buffer.len() as u64));
        self.0.extend_from_slice(buffer);
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The app has one place, and a page of 8 MB is on its way to a visitor who needs over three seconds for it: longer than a request may take.
#[test]
fn a_visitor_who_reads_slowly_holds_no_place_of_the_app() {
    for target in ["/big?n=8000000", "/nolen?n=8000000"] {
        let rig = rig(Limits { start_wait_seconds: 30, ..test_limits() });
        let runner = live(&rig, "memory_mb = 64, request_seconds = 2, queue_seconds = 1");
        let instance = runner.lookup("blog.test", None).unwrap();
        let pid = instance.view()["pid"].clone();
        thread::scope(|scope| {
            let slow = scope.spawn(|| {
                let mut visitor = ReadsSlowly(Vec::new());
                let began = Instant::now();
                serve(&runner, &request("GET", target, &[]), &mut Cursor::new(Vec::<u8>::new()), &mut visitor);
                (visitor.0, began.elapsed())
            });
            thread::sleep(Duration::from_millis(1000));
            let began = Instant::now();
            let (head, _, _) = visit(&runner, &request("GET", "/ok", &[]), b"");
            assert!(status_of(&head) == 200 && began.elapsed() < Duration::from_millis(900), "{target}: {head} {:?}", began.elapsed());
            let (read, took) = slow.join().unwrap();
            assert!(took > Duration::from_secs(2), "{target}: {took:?}");
            let letters = read.iter().filter(|byte| matches!(byte, b'x' | b'y')).count();
            assert!(letters >= 8_000_000 && letters < 8_000_100, "{target}: {letters}");
        });
        assert_eq!(instance.view()["pid"], pid, "{target}: the app was not started again");
        runner.shutdown();
    }
}

/// Pages without an end take the places of their own site, and no more than its share of the runner.
#[test]
fn pages_without_an_end_stop_their_own_site_for_a_while_and_no_other_one() {
    let limits = Limits { connections: 12, start_waiting: 2, instances: 2, start_wait_seconds: 30, ..test_limits() };
    let share = limits.share_of_a_site();
    let rig = rig(limits);
    let runner = live(&rig, "memory_mb = 64, request_seconds = 10, queue_seconds = 1");
    let dir = rig.scratch.path().join("shop");
    std::fs::create_dir_all(dir.join("tree")).unwrap();
    let text = crate::testkit::author_toml("shop.test", "memory_mb = 64", "");
    std::fs::write(dir.join("sdt.toml"), &text).unwrap();
    let meta = azlin_sdt::sitemeta::parse(&text, &azlin_sdt::sitemeta::Options { mode: azlin_sdt::sitemeta::Mode::Author, program_version: "0.2.0".to_string() }, &azlin_sdt::limits::Limits::default()).unwrap();
    runner.add(crate::plan::Plan::from_meta(&crate::plan::Announce { site: "shop.test".to_string(), version: 1, dir, mode: crate::plan::Mode::Live, secrets: vec![("APP_SECRET".to_string(), "x".to_string())], relay: None, outside: None, apart: false }, &meta).unwrap()).unwrap();
    wait_live(&runner, "shop.test");
    let to_shop = Request { headers: vec![("X-Azrun-Site".to_string(), "shop.test".to_string()), (crate::bridge::PATIENT.to_string(), "1".to_string())], ..request("GET", "/ok", &[]) };
    assert_eq!(status_of(&visit(&runner, &to_shop, b"").0), 200);
    thread::scope(|scope| {
        let many: Vec<_> = (0..12).map(|_| scope.spawn(|| visit(&runner, &request("GET", "/computes", &[]), b""))).collect();
        thread::sleep(Duration::from_millis(300));
        for _ in 0..5 {
            assert_eq!(status_of(&visit(&runner, &to_shop, b"").0), 200);
        }
        assert!(many.iter().any(|one| !one.is_finished()), "the shop answered while the pages of the other site still took their places");
        let answers: Vec<_> = many.into_iter().map(|one| one.join().unwrap()).collect();
        assert!(answers.iter().all(|(head, _, _)| matches!(status_of(head), 503 | 504)), "{answers:?}");
        assert!(answers.iter().filter(|(_, body, _)| String::from_utf8_lossy(body).contains("as many connections as one site gets")).count() >= 12 - share, "{answers:?}");
    });
    // Nobody has to do anything for it to be back.
    let (head, _, _) = visit(&runner, &request("GET", "/ok", &[(crate::bridge::PATIENT, "1")]), b"");
    assert_eq!(status_of(&head), 200, "{head}");
    runner.shutdown();
}

#[test]
fn the_next_visitor_after_a_request_that_hangs_gets_the_new_process() {
    let rig = rig(Limits { start_wait_seconds: 30, ..test_limits() });
    let runner = live(&rig, "memory_mb = 64, request_seconds = 1");
    let old = runner.lookup("blog.test", None).unwrap().view()["pid"].clone();
    thread::scope(|scope| {
        let hangs = scope.spawn(|| visit(&runner, &request("GET", "/hang", &[]), b""));
        thread::sleep(Duration::from_millis(300));
        // These stand in the queue behind it, and one of them has the place as soon as it is free.
        let next: Vec<_> = (0..3).map(|_| scope.spawn(|| visit(&runner, &request("GET", "/ok", &[(crate::bridge::PATIENT, "1")]), b""))).collect();
        assert_eq!(status_of(&hangs.join().unwrap().0), 504);
        for visitor in next {
            let (head, _, _) = visitor.join().unwrap();
            assert_eq!(status_of(&head), 200, "{head}");
        }
    });
    let view = runner.lookup("blog.test", None).unwrap().view();
    assert!(view["restarts"].as_u64() == Some(1) && view["pid"] != old, "{view}");
    runner.shutdown();
}

#[test]
fn who_comes_when_the_process_has_ended_and_nobody_has_looked_yet_gets_the_next_one() {
    let rig = rig(Limits { start_wait_seconds: 30, ..test_limits() });
    let runner = live(&rig, "memory_mb = 64");
    let instance = runner.lookup("blog.test", None).unwrap();
    let port = instance.port().unwrap();
    crate::sys::signal_group(u32::try_from(instance.view()["pid"].as_u64().unwrap()).unwrap(), true);
    while std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
        thread::sleep(Duration::from_millis(1));
    }
    thread::scope(|scope| {
        let visitors: Vec<_> = (0..5).map(|_| scope.spawn(|| visit(&runner, &request("GET", "/ok", &[(crate::bridge::PATIENT, "1")]), b""))).collect();
        for visitor in visitors {
            let (head, _, _) = visitor.join().unwrap();
            assert_eq!(status_of(&head), 200, "{head}");
        }
    });
    assert_eq!(instance.view()["restarts"].as_u64(), Some(1));
    instance.stop();
    assert!(instance.port().is_none() && instance.wait_ready(Duration::from_secs(30)).is_err(), "nobody is sent to a process that is told to stop");
    runner.shutdown();
}

/// The body of a visitor during which the process of the app ends.
struct EndsTheApp<'a> {
    body: Cursor<Vec<u8>>,
    end: Option<Box<dyn FnOnce() + 'a>>,
}

impl std::io::Read for EndsTheApp<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if let Some(end) = self.end.take() {
            end();
        }
        self.body.read(buffer)
    }
}

/// An app that has admitted a request owes it an answer: found and admitted are one step. When the process ends
/// afterwards, the visitor waits for the next process and is not turned away.
#[test]
fn a_request_that_was_let_in_gets_the_next_process_when_the_first_one_ends_during_its_body() {
    let rig = rig(Limits { start_wait_seconds: 30, ..test_limits() });
    let runner = live(&rig, "memory_mb = 64");
    let instance = runner.lookup("blog.test", None).unwrap();
    let pid = u32::try_from(instance.view()["pid"].as_u64().unwrap()).unwrap();
    let end = || {
        assert_eq!(instance.in_flight(), 1, "it counts from the moment it was found");
        crate::sys::signal_group(pid, true);
        // Until the supervisor has seen it: the look-up and the admission of before lay on two sides of this moment.
        let until = Instant::now() + Duration::from_secs(20);
        while instance.stands() == Stands::Started && instance.view()["pid"].as_u64() == Some(u64::from(pid)) {
            assert!(Instant::now() < until, "nobody saw the end of the process");
            thread::sleep(Duration::from_millis(1));
        }
    };
    let mut body = std::io::BufReader::new(EndsTheApp { body: Cursor::new(b"a=1".to_vec()), end: Some(Box::new(end)) });
    let mut out = Vec::new();
    assert!(serve(&runner, &request("POST", "/ok", &[(crate::bridge::PATIENT, "1"), ("Content-Length", "3")]), &mut body, &mut out));
    let head = String::from_utf8_lossy(&out).into_owned();
    assert_eq!(status_of(&head), 200, "{head}");
    assert_eq!((instance.view()["restarts"].as_u64(), instance.in_flight()), (Some(1), 0));
    runner.shutdown();
}

/// The bodies that the runner reads, and whether they come now.
#[derive(Default)]
struct Word {
    read: std::sync::atomic::AtomicUsize,
    given: std::sync::atomic::AtomicBool,
}

/// A body whose first byte comes only when the test says so.
struct Slow<'a>(Option<&'a Word>, Cursor<Vec<u8>>);

impl std::io::Read for Slow<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if let Some(word) = self.0.take() {
            word.read.fetch_add(1, Ordering::SeqCst);
            let end = Instant::now() + Duration::from_secs(25);
            while !word.given.load(Ordering::SeqCst) && Instant::now() < end {
                thread::sleep(Duration::from_millis(1));
            }
        }
        self.1.read(buffer)
    }
}

/// The app has one place, and as many slow bodies come as a site may have: none of them holds the place, and whoever reads is answered at once.
#[test]
fn slow_bodies_up_to_the_limit_keep_nobody_from_an_answer() {
    let rig = rig(Limits { connections: 64, instances: 4, start_waiting: 0, ..test_limits() });
    let most = rig.ctx.limits.bodies();
    assert_eq!((most.of_a_site, most.of_an_address), (8, 2));
    let runner = live(&rig, "memory_mb = 64");
    let post = |address: &str| request("POST", "/echo", &[("Content-Length", "3"), ("X-Forwarded-For", address)]);
    let word = Word::default();
    thread::scope(|scope| {
        let slow = |address: String| {
            let (runner, word, post) = (&runner, &word, &post);
            scope.spawn(move || {
                let mut out = Vec::new();
                serve(runner, &post(&address), &mut std::io::BufReader::new(Slow(Some(word), Cursor::new(b"abc".to_vec()))), &mut out);
                String::from_utf8_lossy(&out).into_owned()
            })
        };
        let until = |count: usize| {
            let end = Instant::now() + Duration::from_secs(20);
            while word.read.load(Ordering::SeqCst) != count {
                assert!(Instant::now() < end, "{word_read} of {count} came in", word_read = word.read.load(Ordering::SeqCst));
                thread::sleep(Duration::from_millis(1));
            }
        };
        let mut all: Vec<_> = (0..2).map(|_| slow("203.0.113.1".to_string())).collect();
        until(2);
        let (head, body, _) = visit(&runner, &post("203.0.113.1"), b"abc");
        assert!(status_of(&head) == 503 && String::from_utf8_lossy(&body).contains("from your address: the app runner takes at most 2 "), "{head}");
        assert_eq!(status_of(&visit(&runner, &post("203.0.113.2"), b"abc").0), 200, "another address still sends");
        all.extend((0..most.of_a_site - 2).map(|at| slow(format!("203.0.113.{}", 10 + at))));
        until(most.of_a_site);
        let began = Instant::now();
        for address in ["203.0.113.1", "203.0.113.200"] {
            assert_eq!(status_of(&visit(&runner, &request("GET", "/ok", &[("X-Forwarded-For", address)]), b"").0), 200);
        }
        assert!(began.elapsed() < Duration::from_secs(5), "{:?}", began.elapsed());
        assert_eq!(status_of(&visit(&runner, &post("203.0.113.200"), b"abc").0), 503, "the site has as many as it gets");
        word.given.store(true, Ordering::SeqCst);
        for one in all {
            let head = one.join().unwrap();
            assert_eq!(status_of(&head), 200, "{head}");
        }
    });
    assert_eq!(status_of(&visit(&runner, &post("203.0.113.1"), b"abc").0), 200, "the places are free again");
    runner.shutdown();
}

#[test]
fn a_request_that_cannot_be_served_gets_a_status_and_a_sentence() {
    let rig = rig(test_limits());
    let runner = live(&rig, "memory_mb = 64");
    let without_site = Request { method: "GET".to_string(), target: "/".to_string(), version: "HTTP/1.1".to_string(), headers: vec![] };
    assert_eq!(status_of(&visit(&runner, &without_site, b"").0), 400);
    let unknown = Request { headers: vec![("X-Azrun-Site".to_string(), "other.test".to_string())], ..without_site.clone() };
    let (head, body, _) = visit(&runner, &unknown, b"");
    assert!(status_of(&head) == 503 && head.contains("Retry-After: 5\r\n") && String::from_utf8_lossy(&body).contains("other.test is not announced"), "{head}");
    assert_eq!(status_of(&visit(&runner, &request("GET", "/", &[("X-Azrun-Version", "9")]), b"").0), 404);
    assert_eq!(status_of(&visit(&runner, &request("GET", "/", &[("X-Azrun-Version", "x")]), b"").0), 400);
    let conflicting = request("POST", "/", &[("Content-Length", "3"), ("Transfer-Encoding", "chunked")]);
    assert_eq!(status_of(&visit(&runner, &conflicting, b"abc").0), 400, "a length and chunking together are refused");
    runner.shutdown();
}

#[test]
fn a_busy_site_turns_a_visitor_away_when_the_queue_is_full_or_the_wait_is_over() {
    let rig = rig(test_limits());
    let runner = live(&rig, "memory_mb = 64, queue = 0, queue_seconds = 1");
    let instance = runner.lookup("blog.test", None).unwrap();
    let held = instance.gate().acquire(1, 10, Duration::from_secs(1)).unwrap();
    let (head, body, _) = visit(&runner, &request("GET", "/ok", &[]), b"");
    assert!(status_of(&head) == 503 && head.contains("Retry-After: 5\r\n") && String::from_utf8_lossy(&body).contains("queue is full"), "{head}");
    drop(held);
    runner.shutdown();
    let rig = crate::testkit::rig(test_limits());
    let runner = live(&rig, "memory_mb = 64, queue = 5, queue_seconds = 1");
    let instance = runner.lookup("blog.test", None).unwrap();
    let held = instance.gate().acquire(1, 10, Duration::from_secs(1)).unwrap();
    let began = Instant::now();
    let (head, body, _) = visit(&runner, &request("GET", "/ok", &[]), b"");
    assert!(status_of(&head) == 503 && String::from_utf8_lossy(&body).contains("busy: try again"), "{head}");
    assert!(began.elapsed() >= Duration::from_millis(900) && began.elapsed() < Duration::from_secs(8), "{:?}", began.elapsed());
    drop(held);
    assert_eq!(status_of(&visit(&runner, &request("GET", "/ok", &[]), b"").0), 200, "the place is free again");
    runner.shutdown();
}

#[test]
fn the_log_has_one_line_for_each_request_without_the_query() {
    let rig = rig(test_limits());
    let runner = live(&rig, "memory_mb = 64");
    let _ = visit(&runner, &request("GET", "/echo?token=hunter2", &[("Cookie", "session=not-in-hex"), ("X-Forwarded-For", "203.0.113.9")]), b"");
    let instance = runner.lookup("blog.test", None).unwrap();
    let lines = instance.logs().tail(50);
    let line = lines.iter().find(|line| line.contains(" request ") && line.contains("GET /echo 200")).unwrap_or_else(|| panic!("{lines:?}"));
    assert!(line.contains("ms ") && line.contains("B v1"), "{line}");
    // None of them can be a piece of the random id of the request.
    for secret in ["hunter2", "not-in-hex", "203.0.113.9"] {
        assert!(!lines.iter().any(|line| line.contains(secret)), "{secret} is not logged: {lines:?}");
    }
    runner.shutdown();
}

#[test]
fn an_app_that_is_still_starting_answers_503_and_a_stopped_version_answers_503() {
    let rig = rig(test_limits());
    let runner = crate::testkit::runner(&rig);
    runner.add(plan(&rig, 1, "memory_mb = 64", "AZRUN_FAKE_APP_START_DELAY_MS = \"1500\"")).unwrap();
    let (head, _, _) = visit(&runner, &request("GET", "/ok", &[]), b"");
    assert!(status_of(&head) == 503 && head.contains("Retry-After: 5\r\n"), "no version is live while the first one starts: {head}");
    let instance = runner.lookup("blog.test", Some(1)).unwrap();
    let (head, body, _) = visit(&runner, &request("GET", "/ok", &[("X-Azrun-Version", "1")]), b"");
    assert!(status_of(&head) == 503 && String::from_utf8_lossy(&body).contains("starting"), "{head}");
    instance.wait_ready(Duration::from_secs(30)).unwrap();
    runner.stop_version("blog.test", 1).unwrap();
    assert!(instance.wait_ended(Duration::from_secs(10)));
    let (head, _, _) = visit(&runner, &request("GET", "/ok", &[("X-Azrun-Version", "1")]), b"");
    assert_eq!(status_of(&head), 503);
    runner.shutdown();
}

/// A runner with the plan of a version whose app starts, but says that it is well only when `well` is called.
fn starting(rig: &Rig) -> (Arc<Runner>, impl Fn()) {
    let flags = rig.scratch.path().join("flags");
    std::fs::create_dir_all(&flags).unwrap();
    std::fs::write(flags.join("unhealthy"), b"").unwrap();
    let runner = runner(rig);
    runner.add(crate::testkit::plan(rig, 1, "memory_mb = 64", &format!("AZRUN_FAKE_APP_FLAGS = \"{}\"", flags.display()))).unwrap();
    (runner, move || std::fs::remove_file(flags.join("unhealthy")).unwrap())
}

#[test]
fn a_request_that_nobody_else_can_take_waits_for_an_app_that_starts() {
    let rig = rig(Limits { start_wait_seconds: 30, ..test_limits() });
    let (runner, well) = starting(&rig);
    let began = Instant::now();
    assert_eq!(status_of(&visit(&runner, &request("GET", "/ok", &[]), b"").0), 503, "another server may have it, so it is told at once");
    assert!(began.elapsed() < Duration::from_secs(10));
    thread::scope(|scope| {
        let waits = scope.spawn(|| visit(&runner, &request("POST", "/echo", &[(crate::bridge::PATIENT, "1"), ("Content-Length", "3")]), b"abc"));
        thread::sleep(Duration::from_millis(300));
        assert!(!waits.is_finished());
        well();
        let (head, body, _) = waits.join().unwrap();
        let body = String::from_utf8_lossy(&body).into_owned();
        assert!(status_of(&head) == 200 && body.ends_with("\n\nabc"), "{head}{body}");
        assert!(!body.to_ascii_lowercase().contains("patient"), "the word between the programs does not reach the app: {body}");
    });
    runner.shutdown();
}

#[test]
fn a_waiting_request_is_told_when_the_time_is_up_and_one_too_many_at_once() {
    let patient = request("GET", "/ok", &[(crate::bridge::PATIENT, "1")]);
    let short = rig(Limits { start_wait_seconds: 1, ..test_limits() });
    let (runner, _) = starting(&short);
    let began = Instant::now();
    let (head, _, _) = visit(&runner, &patient, b"");
    assert!(status_of(&head) == 503 && head.contains("Retry-After: 5\r\n") && began.elapsed() >= Duration::from_secs(1), "{head}");
    // A site that the proxy has not told of yet is waited for right after the start too.
    let began = Instant::now();
    let unknown = Request { headers: vec![("X-Azrun-Site".to_string(), "other.test".to_string()), (crate::bridge::PATIENT.to_string(), "1".to_string())], ..patient.clone() };
    assert!(status_of(&visit(&runner, &unknown, b"").0) == 503 && began.elapsed() >= Duration::from_secs(1));
    runner.shutdown();

    let full = rig(Limits { start_wait_seconds: 60, start_waiting: 0, ..test_limits() });
    let (runner, _) = starting(&full);
    let began = Instant::now();
    assert!(status_of(&visit(&runner, &patient, b"").0) == 503 && began.elapsed() < Duration::from_secs(20));
    runner.shutdown();
}

#[test]
fn an_app_that_failed_is_not_waited_for() {
    let rig = rig(Limits { start_wait_seconds: 60, ..test_limits() });
    let runner = live(&rig, "memory_mb = 64");
    runner.stop_version("blog.test", 1).unwrap();
    assert!(runner.lookup("blog.test", Some(1)).map_or(true, |instance| instance.wait_ended(Duration::from_secs(10))));
    let began = Instant::now();
    assert!(status_of(&visit(&runner, &request("GET", "/ok", &[(crate::bridge::PATIENT, "1")]), b"").0) >= 500 && began.elapsed() < Duration::from_secs(20));
    runner.shutdown();
}

/// A picture of a static route comes from a folder that the app writes, and the app swaps the folder in it for a link to the one of another site.
#[test]
fn a_visitor_gets_no_picture_of_another_site() {
    let rig = rig(test_limits());
    let runner = live_with_files(&rig);
    let (own, foreign) = (files_folder(&rig).join("2026"), rig.scratch.path().join("other-site"));
    for (folder, text) in [(&own, "of this site"), (&foreign, "of the other")] {
        std::fs::create_dir_all(folder).unwrap();
        std::fs::write(folder.join("a.png"), text).unwrap();
    }
    let instance = runner.lookup("blog.test", None).unwrap();
    let app = crate::testkit::Swapper::start(&own, &foreign);
    let read = || {
        let mut text = String::new();
        if let Some(mut found) = mount_file(&instance, &request("GET", "/files/2026/a.png", &[])) {
            found.file.read_to_string(&mut text).unwrap();
        }
        text
    };
    let seen = std::cell::Cell::new(0);
    for number in app.tries(20_000, &seen) {
        let text = read();
        assert_ne!(text, "of the other", "request {number} got the picture of the other site");
        seen.set(seen.get() + u64::from(text == "of this site"));
    }
    app.stop();
    assert_eq!(read(), "of this site");
    std::fs::remove_dir_all(&own).unwrap();
    azul_testroom::named_pipe(&files_folder(&rig).join("pipe.png"));
    assert!(crate::testkit::ends(move || assert!(mount_file(&instance, &request("GET", "/files/pipe.png", &[])).is_none())));
    runner.shutdown();
}
