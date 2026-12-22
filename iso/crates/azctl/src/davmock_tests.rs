//! The off-site target's stand-in (the WebDAV server the stage-0 node copies to) answers as
//! local/mockdav.py did: RFC 4918 class 1 as strictly as a server may, its root never left, the
//! faults and the damage the storage tests inject through its admin port.

use super::*;

fn h<'a>(pairs: &'a [(&'a str, &'a str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn dav() -> (tempfile::TempDir, Dav) {
    let dir = tempfile::tempdir().unwrap();
    let d = Dav::new(dir.path(), None).unwrap();
    (dir, d)
}

fn header<'a>(r: &'a Reply, name: &str) -> Option<&'a str> {
    r.headers
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

#[test]
fn a_file_put_into_a_made_collection_reads_back_whole_and_by_range() {
    let (_dir, d) = dav();
    assert_eq!(d.handle("MKCOL", "/7", &[], b"").status, 201);
    assert_eq!(d.handle("PUT", "/7/v1", &[], b"0123456789").status, 201);
    assert_eq!(
        d.handle("PUT", "/7/v1", &[], b"0123456789").status,
        204,
        "a second PUT replaces"
    );
    assert_eq!(d.handle("GET", "/7/v1", &[], b"").body, b"0123456789");
    let r = d.handle("GET", "/7/v1", &h(&[("range", "bytes=2-5")]), b"");
    assert_eq!((r.status, r.body.as_slice()), (206, &b"2345"[..]));
    assert_eq!(header(&r, "content-range"), Some("bytes 2-5/10"));
    assert_eq!(
        d.handle("GET", "/7/v1", &h(&[("range", "bytes=-3")]), b"")
            .body,
        b"789"
    );
    assert_eq!(
        d.handle("GET", "/7/v1", &h(&[("range", "bytes=20-")]), b"")
            .status,
        416
    );
    let head = d.handle("HEAD", "/7/v1", &[], b"");
    assert_eq!(
        (head.status, header(&head, "content-length")),
        (200, Some("10"))
    );
    assert!(head.body.is_empty());
}

#[test]
fn a_put_without_its_collection_is_a_conflict() {
    let (_dir, d) = dav();
    assert_eq!(d.handle("PUT", "/nope/v1", &[], b"x").status, 409);
}

#[test]
fn requests_need_the_user_and_cannot_leave_the_root() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    let d = Dav::new(&root, Some("u:p")).unwrap();
    assert_eq!(d.handle("GET", "/", &[], b"").status, 401);
    let auth = format!("Basic {}", azlin_proto::b64(b"u:p"));
    let with = h(&[("authorization", auth.as_str())]);
    assert_eq!(
        d.handle(
            "PROPFIND",
            "/",
            &h(&[("authorization", auth.as_str()), ("depth", "0")]),
            b""
        )
        .status,
        207
    );
    assert_eq!(d.handle("PUT", "/../escape", &with, b"x").status, 403);
    assert!(!dir.path().join("escape").exists());
}

#[test]
fn propfind_lists_a_collection_and_delete_and_move_change_it() {
    let (_dir, d) = dav();
    d.handle("MKCOL", "/b", &[], b"");
    d.handle("PUT", "/b/one", &[], b"11");
    d.handle("PUT", "/b/two", &[], b"22");
    let r = d.handle("PROPFIND", "/b", &h(&[("depth", "1")]), b"");
    assert_eq!(r.status, 207);
    let doc = String::from_utf8_lossy(&r.body);
    assert!(doc.contains("<d:href>/b/one</d:href>"), "{doc}");
    assert!(
        doc.contains("<d:getcontentlength>2</d:getcontentlength>"),
        "{doc}"
    );
    assert!(
        doc.contains("<d:href>/b/</d:href>"),
        "the collection itself: {doc}"
    );
    assert_eq!(d.handle("DELETE", "/b/one", &[], b"").status, 204);
    assert_eq!(d.handle("GET", "/b/one", &[], b"").status, 404);
    assert_eq!(
        d.handle("MOVE", "/b/two", &h(&[("destination", "/b/three")]), b"")
            .status,
        201
    );
    assert_eq!(d.handle("GET", "/b/three", &[], b"").body, b"22");
    let full = "http://127.0.0.1:8797/b/four";
    assert_eq!(
        d.handle("MOVE", "/b/three", &h(&[("destination", full)]), b"")
            .status,
        201,
        "a full URL"
    );
    assert_eq!(d.handle("GET", "/b/four", &[], b"").body, b"22");
}

#[test]
fn it_answers_as_strictly_as_rfc_4918_lets_a_server() {
    let (_dir, d) = dav();
    let o = d.handle("OPTIONS", "/", &[], b"");
    assert_eq!(o.status, 200);
    let classes: Vec<&str> = header(&o, "dav")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .collect();
    assert!(classes.contains(&"1"), "{classes:?}");
    for m in ["PUT", "GET", "PROPFIND", "MKCOL", "MOVE", "DELETE"] {
        assert!(header(&o, "allow").unwrap_or_default().contains(m), "{m}");
    }
    let no_depth = d.handle("PROPFIND", "/", &[], b"");
    assert_eq!(no_depth.status, 403, "no Depth is infinity");
    assert!(String::from_utf8_lossy(&no_depth.body).contains("propfind-finite-depth"));
    assert_eq!(
        d.handle("PROPFIND", "/", &h(&[("depth", "infinity")]), b"")
            .status,
        403
    );
    assert_eq!(
        d.handle("PROPFIND", "/", &h(&[("depth", "1")]), b"").status,
        207
    );
    assert_eq!(d.handle("MKCOL", "/a/b", &[], b"").status, 409);
    assert_eq!(d.handle("MKCOL", "/a", &[], b"").status, 201);
    assert_eq!(d.handle("MKCOL", "/a", &[], b"").status, 405);
    assert_eq!(d.handle("MKCOL", "/a/b", &[], b"<x/>").status, 415);
    assert_eq!(d.handle("MKCOL", "/a/b", &[], b"").status, 201);
}

#[test]
fn the_injected_faults_answer_late_or_with_their_status_and_clear() {
    let (_dir, d) = dav();
    assert_eq!(
        d.admin("POST", "/_fault", br#"{"status": 503}"#).status,
        200
    );
    assert_eq!(d.handle("GET", "/", &[], b"").status, 503);
    d.admin("POST", "/_fault", br#"{"status": 507}"#);
    assert_eq!(d.handle("PUT", "/x", &[], b"1").status, 507);
    d.admin("POST", "/_fault", br#"{"latency_ms": 300}"#);
    let started = std::time::Instant::now();
    d.handle("OPTIONS", "/", &[], b"");
    assert!(started.elapsed() >= std::time::Duration::from_millis(300));
    d.admin("POST", "/_fault", br#"{"full_after_bytes": 5}"#);
    assert_eq!(d.handle("PUT", "/a", &[], b"123").status, 201);
    assert_eq!(
        d.handle("PUT", "/b", &[], b"456").status,
        507,
        "3 + 3 bytes pass a budget of 5"
    );
    let stats = d.admin("POST", "/_fault", b"{}");
    let v: serde_json::Value = serde_json::from_slice(&stats.body).unwrap();
    assert!(v["faults"]["status"].is_null(), "{v}");
    assert_eq!(d.handle("PUT", "/b", &[], b"456").status, 201);
    let v: serde_json::Value =
        serde_json::from_slice(&d.admin("GET", "/_stats", b"").body).unwrap();
    assert!(v["requests"]["PUT"].as_u64().unwrap_or(0) >= 3, "{v}");
    assert_eq!(v["files"], 2);
    assert_eq!(d.admin("POST", "/_fault", b"not json").status, 400);
    assert_eq!(d.admin("GET", "/elsewhere", b"").status, 404);
}

/// TESTREVIEW27 r15_client_write_during_the_restores_get_of_that_key: one object's GET is held
/// and counted once it started, so a test writes its key while the restore reads it.
#[test]
fn a_slow_get_holds_only_its_path_and_counts_once_started() {
    let (_dir, d) = dav();
    assert_eq!(d.handle("PUT", "/a-11.obj", &[], b"one").status, 201);
    assert_eq!(d.handle("PUT", "/b-22.obj", &[], b"two").status, 201);
    d.admin(
        "POST",
        "/_fault",
        br#"{"slow_get": {"suffix": "-22.obj", "ms": 300}}"#,
    );
    let started = std::time::Instant::now();
    assert_eq!(d.handle("GET", "/a-11.obj", &[], b"").status, 200);
    assert!(started.elapsed() < std::time::Duration::from_millis(300));
    let stats = |d: &Dav| -> serde_json::Value {
        serde_json::from_slice(&d.admin("GET", "/_stats", b"").body).unwrap()
    };
    assert_eq!(stats(&d)["slow_gets"], 0, "another path is not held");
    let started = std::time::Instant::now();
    let got = d.handle("GET", "/b-22.obj", &[], b"");
    assert_eq!(got.body, b"two");
    assert!(started.elapsed() >= std::time::Duration::from_millis(300));
    assert_eq!(stats(&d)["slow_gets"], 1);
    d.admin("POST", "/_fault", b"{}");
    assert_eq!(stats(&d)["slow_gets"], 0, "a new fault counts afresh");
}

#[test]
fn a_lying_target_acknowledges_puts_it_never_stores() {
    let (_dir, d) = dav();
    d.handle("MKCOL", "/g", &[], b"");
    d.admin("POST", "/_fault", br#"{"drop_puts": 2}"#);
    assert_eq!(d.handle("PUT", "/g/one", &[], b"1").status, 201);
    assert_eq!(
        d.handle("PUT", "/g/two", &[], b"2").status,
        201,
        "acknowledged like any other PUT"
    );
    assert_eq!(d.handle("GET", "/g/one", &[], b"").body, b"1");
    assert_eq!(
        d.handle("GET", "/g/two", &[], b"").status,
        404,
        "every second PUT was never stored"
    );
    let v: serde_json::Value =
        serde_json::from_slice(&d.admin("POST", "/_fault", b"{}").body).unwrap();
    assert_eq!(v["dropped"], serde_json::json!(["/g/two"]));
}

#[test]
fn damage_deletes_or_flips_a_stored_file_behind_the_copiers_back() {
    let (_dir, d) = dav();
    d.handle("MKCOL", "/h", &[], b"");
    d.handle("PUT", "/h/a.obj", &[], b"aaaa");
    d.handle("PUT", "/h/b.obj", &[], b"bbbb");
    let v: serde_json::Value = serde_json::from_slice(
        &d.admin(
            "POST",
            "/_damage",
            br#"{"path": "/h/a.obj", "mode": "delete"}"#,
        )
        .body,
    )
    .unwrap();
    assert_eq!(v["damaged"], serde_json::json!(["/h/a.obj"]));
    assert_eq!(d.handle("GET", "/h/a.obj", &[], b"").status, 404);
    let v: serde_json::Value = serde_json::from_slice(
        &d.admin(
            "POST",
            "/_damage",
            br#"{"suffix": ".obj", "nth": 0, "mode": "flip"}"#,
        )
        .body,
    )
    .unwrap();
    assert_eq!(v["damaged"], serde_json::json!(["/h/b.obj"]));
    let flipped = d.handle("GET", "/h/b.obj", &[], b"").body;
    assert_ne!(flipped, b"bbbb");
    assert_eq!(flipped.len(), 4, "a flipped byte keeps the size");
}

/// `mode: find` names a stored file and changes nothing, so a test can damage a file beside it
/// (its sidecar).
#[test]
fn find_names_a_stored_file_and_changes_nothing() {
    let (_dir, d) = dav();
    d.handle("MKCOL", "/f", &[], b"");
    d.handle("PUT", "/f/a.obj", &[], b"aaaa");
    d.handle("PUT", "/f/a.json", &[], b"{}");
    let v: serde_json::Value = serde_json::from_slice(
        &d.admin(
            "POST",
            "/_damage",
            br#"{"suffix": ".obj", "nth": 0, "mode": "find"}"#,
        )
        .body,
    )
    .unwrap();
    assert_eq!(v["damaged"], serde_json::json!(["/f/a.obj"]));
    assert_eq!(
        d.handle("GET", "/f/a.obj", &[], b"").body,
        b"aaaa",
        "unchanged"
    );
    let v: serde_json::Value = serde_json::from_slice(
        &d.admin(
            "POST",
            "/_damage",
            br#"{"path": "/f/a.json", "mode": "delete"}"#,
        )
        .body,
    )
    .unwrap();
    assert_eq!(v["damaged"], serde_json::json!(["/f/a.json"]));
    assert_eq!(d.handle("GET", "/f/a.json", &[], b"").status, 404);
}
