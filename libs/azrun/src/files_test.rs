use std::io::Cursor;

use super::*;
use crate::testkit::{live, running, test_limits, Scratch};

fn folder(scratch: &Scratch) -> Folder {
    let path = scratch.path().join("uploads");
    fs::create_dir_all(&path).unwrap();
    Folder { path, quota_mb: 1, exclusive: false }
}

fn write(folder: &Folder, path: &str, text: &str, modified: u64) -> Result<(), ApiError> {
    put(folder, path, modified, text.len() as u64, &mut Cursor::new(text.as_bytes().to_vec()), 1)
}

#[test]
fn a_file_is_written_with_its_date_named_read_and_taken_away() {
    let scratch = Scratch::new("files");
    let folder = folder(&scratch);
    write(&folder, "2026/12/a b.png", "hello", 5_000_000_007).unwrap();
    assert_eq!(list(&folder.path).unwrap(), "5 5000000007 2026/12/a%20b.png\n");
    let mut text = String::new();
    open(&folder.path, "2026/12/a b.png").unwrap().read_to_string(&mut text).unwrap();
    assert_eq!(text, "hello");
    remove(&folder, "2026/12/a b.png").unwrap();
    remove(&folder, "2026/12/a b.png").unwrap();
    assert_eq!(list(&folder.path).unwrap(), "");
    assert!(!folder.path.join("2026").exists(), "the folders that are empty go too");
    assert!(folder.path.is_dir());
}

#[test]
fn a_path_that_leaves_the_folder_or_goes_through_a_link_is_refused() {
    let scratch = Scratch::new("files");
    let folder = folder(&scratch);
    fs::create_dir_all(scratch.path().join("secret")).unwrap();
    fs::write(scratch.path().join("secret/key"), "k").unwrap();
    std::os::unix::fs::symlink(scratch.path().join("secret"), folder.path.join("way")).unwrap();
    for path in ["", "/etc/passwd", "../secret/key", "a/../b", "a//b", "./a", "a\nb", &"x".repeat(MOST_PATH + 1), "way/key", ".azrun-part-1-1"] {
        assert!(write(&folder, path, "x", 1).is_err(), "{path:?}");
        assert!(open(&folder.path, path).is_none(), "{path:?}");
    }
    assert!(remove(&folder, "way/key").is_err());
    assert_eq!(fs::read_to_string(scratch.path().join("secret/key")).unwrap(), "k");
    assert_eq!(list(&folder.path).unwrap(), "", "a link is not named");
}

#[test]
fn a_file_over_the_quota_or_cut_short_leaves_nothing_behind() {
    let scratch = Scratch::new("files");
    let folder = folder(&scratch);
    write(&folder, "kept", "old", 1).unwrap();
    assert_eq!(put(&folder, "kept", 2, 2 * 1024 * 1024, &mut Cursor::new(Vec::new()), 1).unwrap_err().status, 413);
    assert!(put(&folder, "kept", 2, 10, &mut Cursor::new(b"abc".to_vec()), 2).is_err());
    assert_eq!(fs::read_dir(&folder.path).unwrap().count(), 1, "no part of a file stays");
    assert_eq!(fs::read_to_string(folder.path.join("kept")).unwrap(), "old");
}

#[test]
fn the_calls_reach_the_folder_of_a_live_site_and_never_a_database() {
    let running = running(test_limits());
    live(&running, 1, "");
    let call = |method: &str, target: &str, body: &[u8]| crate::client::call(&running.socket, method, target, &[], body, Duration::from_secs(10)).unwrap();
    // The folder of the fake app is exclusive: it holds a database.
    assert_eq!(call("GET", "/v1/files?site=blog.test&folder=db", b"").status, 409);
    assert_eq!(call("PUT", "/v1/file?site=blog.test&folder=db&path=a&modified=1", b"x").status, 409);
    assert_eq!(call("GET", "/v1/files?site=blog.test&folder=none", b"").status, 404);
    assert_eq!(call("GET", "/v1/files?site=other.test&folder=db", b"").status, 404);
    assert_eq!(call("GET", "/v1/files", b"").status, 400);
}

#[test]
fn the_mark_of_a_full_folder_stays_on_its_server_and_holds_larger_files_off() {
    let scratch = Scratch::new("files");
    let folder = folder(&scratch);
    write(&folder, "a", "12345", 1).unwrap();
    fs::write(folder.path.join(crate::quota::FULL_MARKER), "full").unwrap();
    assert_eq!(list(&folder.path).unwrap(), "5 1 a\n");
    assert!(write(&folder, crate::quota::FULL_MARKER, "x", 1).is_err() && remove(&folder, crate::quota::FULL_MARKER).is_err());
    let put_as = |path: &str, text: &str, number: u64| put(&folder, path, 9, text.len() as u64, &mut Cursor::new(text.as_bytes().to_vec()), number).map_err(|error| error.status);
    assert_eq!((put_as("b", "x", 2), put_as("a", "123456", 3), put_as("a", "123", 4)), (Err(507), Err(507), Ok(())));
}

#[test]
fn a_file_goes_in_and_out_and_away_over_the_socket() {
    let running = running(test_limits());
    let dir = running.rig.scratch.path().join("version-1");
    fs::create_dir_all(dir.join("tree")).unwrap();
    fs::write(dir.join("sdt.toml"), crate::testkit::author_toml("blog.test", "", "\n[[run.mount]]\nguest = \"/data/uploads\"\npersist = \"uploads\"\nquota_mb = 1\n")).unwrap();
    let body = serde_json::json!({ "site": "blog.test", "version": 1, "dir": dir.display().to_string(), "mode": "live", "secrets": { "APP_SECRET": "s" } }).to_string();
    assert_eq!(crate::client::post_json(&running.socket, "/v1/version", &body).unwrap().status, 200);
    let call = |method: &str, target: &str, body: &[u8]| crate::client::call(&running.socket, method, target, &[], body, Duration::from_secs(10)).unwrap();
    let file = "/v1/file?site=blog.test&folder=uploads&path=2026/a%20b.png";
    assert_eq!(call("GET", file, b"").status, 404);
    assert_eq!(call("PUT", &format!("{file}&modified=7000000001"), b"picture").status, 200);
    let got = call("GET", file, b"");
    assert_eq!((got.status, got.body.as_slice(), got.header("X-Modified")), (200, &b"picture"[..], Some("7000000001")));
    assert_eq!(call("GET", "/v1/files?site=blog.test&folder=uploads", b"").text(), "7 7000000001 2026/a%20b.png\n");
    assert_eq!(call("PUT", &format!("{file}&modified=x"), b"y").status, 400);
    assert_eq!(call("DELETE", file, b"").status, 200);
    assert_eq!(call("GET", "/v1/files?site=blog.test&folder=uploads", b"").text(), "");
}
