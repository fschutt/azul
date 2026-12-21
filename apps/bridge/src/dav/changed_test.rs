//! What another device does to a file while a WebDAV client works on it, and what a file may do in a
//! browser.

use super::*;
use crate::memory::memory_test::ChangedAfterLook;

fn changed(
    key: &str,
    change: impl FnOnce(&MemoryDrive) + Send + 'static,
) -> (Arc<MemoryDrive>, Dav) {
    let inner = drive();
    let dav = dav_over(Arc::new(ChangedAfterLook::new(inner.clone(), key, change)));
    (inner, dav)
}

/// `If-Match` was compared before the body came, and the file was then written over whatever was
/// there: a save another device made during the upload was gone, and the client heard 204.
#[test]
fn a_save_another_device_made_during_an_upload_is_not_written_over() {
    let etag = format!("\"{}\"", drive().head("docs/a.txt").unwrap().etag.unwrap());
    let (inner, dav) = changed("docs/a.txt", |d| {
        d.put("docs/a.txt", b"the other device's").unwrap()
    });
    let answer = dav.respond(&head("PUT", "/docs/a.txt", &[("If-Match", &etag)]), b"mine");
    assert_eq!(
        answer.status,
        Status::PRECONDITION_FAILED,
        "{}",
        text(&answer)
    );
    assert_eq!(inner.get("docs/a.txt").unwrap(), b"the other device's");

    let (inner, dav) = changed("docs/new.txt", |d| {
        d.put("docs/new.txt", b"theirs").unwrap()
    });
    let answer = dav.respond(
        &head("PUT", "/docs/new.txt", &[("If-None-Match", "*")]),
        b"mine",
    );
    assert_eq!(answer.status, Status::PRECONDITION_FAILED);
    assert_eq!(inner.get("docs/new.txt").unwrap(), b"theirs");

    let (inner, dav) = changed("docs/a.txt", |d| {
        d.put("docs/a.txt", b"the other device's").unwrap()
    });
    let answer = dav.respond(&head("DELETE", "/docs/a.txt", &[("If-Match", &etag)]), b"");
    assert_eq!(answer.status, Status::PRECONDITION_FAILED);
    assert_eq!(inner.get("docs/a.txt").unwrap(), b"the other device's");

    // A client that asks for nothing writes, as before.
    let (inner, dav) = changed("docs/a.txt", |d| {
        d.put("docs/a.txt", b"the other device's").unwrap()
    });
    let answer = dav.respond(&head("PUT", "/docs/a.txt", &[]), b"mine");
    assert_eq!(answer.status, Status::NO_CONTENT);
    assert_eq!(inner.get("docs/a.txt").unwrap(), b"mine");
}

/// A lock on a name nothing had made an empty file, over one another device made since the look.
#[test]
fn a_lock_never_empties_a_file_that_was_made_meanwhile() {
    let (inner, dav) = changed("docs/new.txt", |d| {
        d.put("docs/new.txt", b"theirs").unwrap()
    });
    let locked = dav.respond(&head("LOCK", "/docs/new.txt", &[]), &lock_body("exclusive"));
    assert_eq!(locked.status, Status::OK, "it was there: {}", text(&locked));
    assert_eq!(inner.get("docs/new.txt").unwrap(), b"theirs");
}

/// A MOVE over a file copied the source and then deleted it by its name: a version another device
/// saved in between was gone, and the copy was the older one.
#[test]
fn a_move_never_deletes_a_version_it_did_not_copy() {
    let inner = drive();
    let changing = ChangedAfterLook::new(inner.clone(), "docs/a.txt", |d| {
        d.put("docs/a.txt", b"saved since").unwrap();
    });
    let dav = dav_over(Arc::new(changing.after_read()));
    let to = [("Destination", "http://127.0.0.1/docs/b%20b.pdf")];
    let answer = dav.respond(&head("MOVE", "/docs/a.txt", &to), b"");
    assert_eq!(
        answer.status,
        Status::PRECONDITION_FAILED,
        "{}",
        text(&answer)
    );
    assert_eq!(inner.get("docs/a.txt").unwrap(), b"saved since");
}

/// `Overwrite: F` was answered by one look: a file another device put under the name while the copy was
/// made was gone, and the client heard 201.
#[test]
fn a_copy_that_replaces_nothing_leaves_what_was_made_meanwhile() {
    let free = |to: &'static str| [("Destination", to), ("Overwrite", "F")];
    for method in ["COPY", "MOVE"] {
        let (inner, dav) = changed("docs/new.txt", |d| {
            d.put("docs/new.txt", b"theirs").unwrap();
        });
        let mut there = inner.keys();
        there.push("docs/new.txt".to_string());
        there.sort();
        let answer = dav.respond(&head(method, "/docs/a.txt", &free("/docs/new.txt")), b"");
        assert_eq!(answer.status, Status::PRECONDITION_FAILED, "{method}: {}", text(&answer));
        assert_eq!(inner.get("docs/new.txt").unwrap(), b"theirs", "{method}");
        assert_eq!(inner.keys(), there, "{method}: the source stays, and no copy is left beside the name");
    }

    // A folder of that name, made while the first file was copied.
    let inner = drive();
    let changing = ChangedAfterLook::new(inner.clone(), "docs/a.txt", |d| {
        d.put("backup/a.txt", b"theirs").unwrap();
    });
    let dav = dav_over(Arc::new(changing.after_read()));
    let answer = dav.respond(&head("COPY", "/docs/", &free("/backup/")), b"");
    assert_eq!(answer.status, Status::PRECONDITION_FAILED, "{}", text(&answer));
    assert_eq!(inner.get("backup/a.txt").unwrap(), b"theirs");
    assert!(!inner.keys().iter().any(|key| key.contains("azul-new")), "{:?}", inner.keys());

    // Nobody came between: the copy is there, whole.
    let inner = drive();
    let dav = dav_over(inner.clone());
    for (from, to) in [("/docs/a.txt", "/docs/new.txt"), ("/docs/", "/backup/")] {
        let answer = dav.respond(&head("COPY", from, &free(to)), b"");
        assert_eq!(answer.status, Status::CREATED, "{to}: {}", text(&answer));
    }
    assert_eq!(inner.get("docs/new.txt").unwrap(), b"hello world");
    assert_eq!(inner.get("backup/a.txt").unwrap(), b"hello world");
    assert!(!inner.keys().iter().any(|key| key.contains("azul-new")), "{:?}", inner.keys());
}

/// A bridge that was killed before the copy went into place leaves it beside the name: the next one
/// deletes it, whatever has the name by then.
#[test]
fn a_copy_that_was_cut_before_its_place_is_cleaned_up() {
    for taken in [false, true] {
        let inner = drive();
        inner.put("docs/new.txt.azul-new-1000-4242-0", b"half").unwrap();
        if taken {
            inner.put("docs/new.txt", b"theirs").unwrap();
        }
        let intent = SwapIntent {
            key: String::from("docs/a.txt"),
            target: String::from("docs/new.txt"),
            beside: String::from("docs/new.txt.azul-new-1000-4242-0"),
            aside: String::from("docs/new.txt.azul-old-1000-4242-0"),
            folder: false,
            destination_is_folder: false,
            moving: false,
            onto_free: true,
        };
        let records = SwapRecords::in_memory();
        records.put("1000-4242-0", &serde_json::to_vec(&intent).unwrap()).unwrap();
        let dav = dav_keeping(inner.clone(), records.clone());
        assert_eq!(dav.respond(&head("GET", "/docs/a.txt", &[]), b"").status, Status::OK);
        assert!(!inner.keys().iter().any(|key| key.contains("azul-new")), "{:?}", inner.keys());
        assert_eq!(inner.get("docs/new.txt").ok(), taken.then(|| b"theirs".to_vec()));
        assert!(records.stamps().unwrap().is_empty());
    }
}

/// `curl -C -` sends the rest of a file with `Content-Range`: it took the whole file's place.
#[test]
fn a_part_of_a_file_never_takes_the_files_place() {
    let drive = drive();
    let dav = dav_on(drive.clone(), 0);
    let part = [("Content-Range", "bytes 6-10/11")];
    let answer = dav.respond(&head("PUT", "/docs/a.txt", &part), b"world");
    assert_eq!(answer.status, Status::BAD_REQUEST);
    assert_eq!(drive.get("docs/a.txt").unwrap(), b"hello world");
}

/// A page another person put into a shared folder ran its script at the address where the browser
/// is signed in, and could read every file of the drive.
#[test]
fn a_file_opened_in_a_browser_runs_no_script() {
    let drive = drive();
    drive
        .put("docs/page.html", b"<script>fetch('/')</script>")
        .unwrap();
    drive.put("docs/drawing.svg", b"<svg/>").unwrap();
    drive.put("docs/film.mp4", b"film").unwrap();
    let dav = dav_on(drive, 0);
    for path in ["/docs/page.html", "/docs/drawing.svg", "/docs/a.txt"] {
        let answer = dav.respond(&head("GET", path, &[]), b"");
        assert_eq!(answer.status, Status::OK);
        assert_eq!(
            answer.header("X-Content-Type-Options"),
            Some("nosniff"),
            "{path}"
        );
        let policy = answer.header("Content-Security-Policy").unwrap_or_default();
        assert!(
            policy.starts_with("sandbox;") && policy.contains("default-src 'none'"),
            "{path}: {policy}"
        );
    }
    let film = head("GET", "/docs/film.mp4", &[]);
    let answer = dav.respond(&film, b"");
    assert_eq!(answer.header("X-Content-Type-Options"), Some("nosniff"));
    assert_eq!(
        answer.header("Content-Security-Policy"),
        None,
        "the browser may play it"
    );
}
