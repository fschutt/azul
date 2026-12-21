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
    assert!(put(&folder, "kept", 2, 10, &mut Cursor::new(b"abc".to_vec()), 1).is_err());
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
