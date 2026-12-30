use std::{cell::Cell, io::Cursor};

use super::*;
use crate::testkit::{ends, running, test_limits, Scratch, Swapper};

fn folder(scratch: &Scratch) -> Folder {
    let path = scratch.path().join("uploads");
    fs::create_dir_all(&path).unwrap();
    Folder { path, old: scratch.path().join("old"), notes: Notes::of(scratch.path(), "blog.test", "uploads"), keep_free: 0 }
}

fn write(folder: &Folder, path: &str, was: Was, text: &str, date: u64) -> Result<(), ApiError> {
    put(folder, path, was, date, 1, text.len() as u64, &mut Cursor::new(text.as_bytes().to_vec()), date)
}

/// The files of the listing, without its mark.
fn named(folder: &Folder) -> String {
    let text = list(folder).unwrap();
    let (mark, files) = text.split_once('\n').unwrap();
    assert!(mark.starts_with("mark ") && mark.len() > 10, "{mark}");
    files.to_string()
}

/// Every file among the old ones, with its text.
fn old(folder: &Folder) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut pending = vec![folder.old.clone()];
    while let Some(at) = pending.pop() {
        for entry in fs::read_dir(at).into_iter().flatten().flatten() {
            if entry.path().is_dir() {
                pending.push(entry.path());
            } else if entry.file_name() != SIZE {
                found.push((entry.file_name().into_string().unwrap(), fs::read_to_string(entry.path()).unwrap()));
            }
        }
    }
    found.sort();
    found
}

#[test]
fn a_file_is_written_with_its_date_named_read_and_put_away() {
    let scratch = Scratch::new("files");
    let folder = folder(&scratch);
    write(&folder, "2026/12/a b.png", Was::None, "hello", 5_000_000_007).unwrap();
    assert_eq!(named(&folder), "5 5000000007 2026/12/a%20b.png\n");
    let mut text = String::new();
    open(&folder.path, "2026/12/a b.png").unwrap().0.read_to_string(&mut text).unwrap();
    assert_eq!(text, "hello");
    write(&folder, "2026/12/a b.png", Was::File(5, 5_000_000_007), "second", 6).unwrap();
    remove(&folder, "2026/12/a b.png", Was::File(6, 6), 1).unwrap();
    remove(&folder, "2026/12/a b.png", Was::File(6, 6), 1).unwrap();
    assert_eq!(named(&folder), "");
    assert!(!folder.path.join("2026").exists(), "the folders that are empty go too");
    assert_eq!(old(&folder), [("a b.png".to_string(), "hello".to_string()), ("a b.png.1".to_string(), "second".to_string())], "nothing is deleted");
}

/// A plugin writes its log with every visitor, and each one comes here as a new file.
#[test]
fn the_old_files_take_no_more_room_than_the_folder_may_have_and_the_oldest_go_first() {
    const MIB: usize = 1024 * 1024;
    let scratch = Scratch::new("files");
    let folder = folder(&scratch);
    let text = |number: u64| format!("{number:08}").repeat(MIB / 8);
    let mut was = Was::None;
    write(&folder, "first", Was::None, "x", 1).unwrap();
    remove(&folder, "first", Was::File(1, 1), 10).unwrap();
    for number in 1..=100 {
        put(&folder, "log/shop.log", was, number, 10, MIB as u64, &mut Cursor::new(text(number).into_bytes()), number).unwrap();
        was = Was::File(MIB as u64, number);
        let sum: usize = old(&folder).iter().map(|(_, text)| text.len()).sum();
        assert!(sum <= 10 * MIB, "after {number}: {sum}");
    }
    assert_eq!(fs::read_to_string(folder.path.join("log/shop.log")).unwrap(), text(100));
    let kept: Vec<String> = old(&folder).into_iter().map(|(_, text)| text[..8].to_string()).collect();
    assert!(kept.len() >= 8 && kept.contains(&format!("{:08}", 99)) && !kept.contains(&format!("{:08}", 80)) && !kept.contains(&"x".to_string()), "{kept:?}");
    // The number that is written down is lost: it is counted again.
    fs::write(folder.old.join(SIZE), "never").unwrap();
    assert_eq!(Old::open(&folder).unwrap().bytes as usize, kept.len() * MIB);
}

#[test]
fn nothing_is_written_that_fills_the_disk_and_old_files_give_way_when_that_helps() {
    let scratch = Scratch::new("files");
    let mut folder = folder(&scratch);
    write(&folder, "kept", Was::None, "old", 1).unwrap();
    write(&folder, "kept", Was::File(3, 1), "new", 2).unwrap();
    folder.keep_free = u64::MAX;
    let refused = write(&folder, "more", Was::None, "x", 1).unwrap_err();
    assert_eq!((refused.status, refused.text.contains("nearly full")), (507, true), "{}", refused.text);
    assert_eq!((named(&folder).as_str(), old(&folder).len()), ("3 2 kept\n", 1), "and no old file goes for nothing");
}

/// What the app wrote while a copy was on its way stays.
#[test]
fn a_file_that_is_another_one_by_now_is_neither_replaced_nor_taken_away() {
    let scratch = Scratch::new("files");
    let folder = folder(&scratch);
    write(&folder, "a", Was::None, "of the app", 9).unwrap();
    for was in [Was::None, Was::File(10, 8), Was::File(9, 9)] {
        assert_eq!(write(&folder, "a", was, "a copy", 3).unwrap_err().status, 409, "{was:?}");
        if was != Was::None {
            assert_eq!(remove(&folder, "a", was, 1).unwrap_err().status, 409, "{was:?}");
        }
    }
    assert_eq!(write(&folder, "b", Was::File(1, 1), "a copy", 3).unwrap_err().status, 409, "the app took it away");
    assert_eq!((named(&folder).as_str(), old(&folder).len()), ("10 9 a\n", 0));
}

/// Files that cannot be read must never look like files that are gone: the other servers would take theirs away.
#[test]
fn a_part_that_cannot_be_read_is_an_error_and_another_folder_has_another_mark() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new("files");
    let folder = folder(&scratch);
    write(&folder, "2026/a", Was::None, "x", 1).unwrap();
    let first = list(&folder).unwrap();
    assert_eq!(list(&folder).unwrap(), first, "the mark stays");
    // An administrator reads what nobody may.
    if fs::metadata("/proc/self").is_ok_and(|meta| meta.uid() != 0) {
        fs::set_permissions(folder.path.join("2026"), fs::Permissions::from_mode(0o000)).unwrap();
        assert!(list(&folder).is_err());
        fs::set_permissions(folder.path.join("2026"), fs::Permissions::from_mode(0o750)).unwrap();
    }
    assert!(list(&Folder { path: folder.path.join("none"), ..folder.clone() }).is_err());
    fs::rename(&folder.path, scratch.path().join("elsewhere")).unwrap();
    fs::create_dir(&folder.path).unwrap();
    assert_ne!(list(&folder).unwrap().lines().next(), first.lines().next(), "an empty folder in the place of the disk that is not mounted");
}

#[test]
fn a_path_that_leaves_the_folder_or_goes_through_a_link_is_refused() {
    let scratch = Scratch::new("files");
    let folder = folder(&scratch);
    fs::create_dir_all(scratch.path().join("secret")).unwrap();
    fs::write(scratch.path().join("secret/key"), "k").unwrap();
    std::os::unix::fs::symlink(scratch.path().join("secret"), folder.path.join("way")).unwrap();
    for path in ["", "/etc/passwd", "../secret/key", "a/../b", "a//b", "./a", "a\nb", &"x".repeat(MOST_PATH + 1), "way/key", ".azrun-part-1-1"] {
        assert!(write(&folder, path, Was::None, "x", 1).is_err(), "{path:?}");
        assert!(open(&folder.path, path).is_none(), "{path:?}");
        assert!(remove(&folder, path, Was::File(1, 1), 1).is_err() || path == "way/key", "{path:?}");
    }
    assert!(remove(&folder, "way/key", Was::File(1, 1), 1).is_err());
    assert_eq!(fs::read_to_string(scratch.path().join("secret/key")).unwrap(), "k");
    assert_eq!(named(&folder), "", "a link is not named");
}

#[test]
fn a_file_over_the_quota_or_cut_short_leaves_nothing_behind() {
    let scratch = Scratch::new("files");
    let folder = folder(&scratch);
    write(&folder, "kept", Was::None, "old", 1).unwrap();
    assert_eq!(put(&folder, "kept", Was::File(3, 1), 2, 1, 2 * 1024 * 1024, &mut Cursor::new(Vec::new()), 1).unwrap_err().status, 413);
    assert!(put(&folder, "kept", Was::File(3, 1), 2, 1, 10, &mut Cursor::new(b"abc".to_vec()), 2).is_err());
    assert_eq!(fs::read_dir(&folder.path).unwrap().count(), 1, "no part of a file stays");
    assert_eq!(fs::read_to_string(folder.path.join("kept")).unwrap(), "old");
    folder.notes.say_full(true).unwrap();
    assert_eq!(write(&folder, "more", Was::None, "x", 1).unwrap_err().status, 507);
    assert_eq!(write(&folder, "kept", Was::File(3, 1), "larger", 1).unwrap_err().status, 507);
    write(&folder, "kept", Was::File(3, 1), "sm", 1).unwrap();
}

#[test]
fn a_file_goes_in_and_out_and_away_over_the_socket_before_the_app_is_there() {
    let running = running(test_limits());
    let call = |method: &str, target: &str, body: &[u8]| crate::client::call(&running.socket, method, target, &[(crate::network::HEADER, running.network.as_str())], body, Duration::from_secs(10)).unwrap();
    let file = "/v1/file?site=blog.test&folder=uploads&path=2026/a%20b.png";
    assert_eq!(call("GET", file, b"").status, 404);
    assert_eq!(call("PUT", &format!("{file}&modified=7000000001&quota=1&was=none"), b"picture").status, 200);
    let got = call("GET", file, b"");
    assert_eq!((got.status, got.body.as_slice(), got.header("X-Modified")), (200, &b"picture"[..], Some("7000000001")));
    assert!(call("GET", "/v1/files?site=blog.test&folder=uploads", b"").text().ends_with("\n7 7000000001 2026/a%20b.png\n"));
    for bad in ["&modified=x&quota=1&was=none", "&modified=1&quota=1&was=never", "&modified=1&was=none", "&modified=1&quota=1"] {
        assert_eq!(call("PUT", &format!("{file}{bad}"), b"y").status, 400, "{bad}");
    }
    assert_eq!(call("PUT", &format!("{file}&modified=1&quota=1&was=none"), b"y").status, 409);
    assert_eq!(call("DELETE", &format!("{file}&quota=1&was=7-7000000001"), b"").status, 200);
    assert_eq!(call("GET", "/v1/files?site=blog.test&folder=uploads", b"").text().lines().count(), 1);
    for bad in ["site=..&folder=uploads", "site=blog.test&folder=../x", "site=blog.test&folder=", "folder=uploads"] {
        assert_eq!(call("GET", &format!("/v1/files?{bad}"), b"").status, 400, "{bad}");
    }
}

/// Two sites: the folder `uploads` of the first with the folder `2026` in it, and the folder `2026` of the second. Each has `COUNT` files of the
/// same names, lengths and dates, so nothing but their text says whose they are.
fn two_sites(scratch: &Scratch, count: usize) -> (Folder, PathBuf) {
    let folder = folder(scratch);
    let foreign = scratch.path().join("other-site/2026");
    for (at, text) in [(folder.path.join("2026"), "of this site"), (foreign.clone(), "of the other")] {
        fs::create_dir_all(&at).unwrap();
        for number in 0..count {
            fs::write(at.join(number.to_string()), text).unwrap();
            File::options().write(true).open(at.join(number.to_string())).unwrap().set_modified(UNIX_EPOCH + Duration::from_nanos(5)).unwrap();
        }
    }
    (folder, foreign)
}

/// A site may write its folder while the runner works in it. What it swaps there never makes the runner read, write or take away a file of another
/// site.
#[test]
fn a_site_that_swaps_a_folder_for_a_link_gets_no_file_of_another_site() {
    let scratch = Scratch::new("files");
    let (folder, foreign) = two_sites(&scratch, 1);
    let app = Swapper::start(&folder.path.join("2026"), &foreign);
    let read = || {
        let mut text = String::new();
        if let Some((mut file, _)) = open(&folder.path, "2026/0") {
            file.read_to_string(&mut text).unwrap();
        }
        text
    };
    let own = Cell::new(0);
    for request in app.tries(20_000, &own) {
        let text = read();
        assert_ne!(text, "of the other", "request {request} got the file of the other site");
        own.set(own.get() + u64::from(text == "of this site"));
    }
    app.stop();
    assert_eq!(read(), "of this site");
}

#[test]
fn a_site_that_swaps_a_folder_for_a_link_puts_no_file_into_the_folder_of_another_site() {
    let scratch = Scratch::new("files");
    let (folder, foreign) = two_sites(&scratch, 1);
    let app = Swapper::start(&folder.path.join("2026"), &foreign);
    let write = |request: usize| write(&folder, &format!("2026/new-{request}"), Was::None, "x", 1);
    let written = Cell::new(0);
    for request in app.tries(5_000, &written) {
        // a write in the moment where the folder is a link is refused; what counts is where the file is
        written.set(written.get() + u64::from(write(request).is_ok()));
        assert_eq!(fs::read_dir(&foreign).unwrap().count(), 1, "request {request} wrote into the folder of the other site");
    }
    app.stop();
    write(usize::MAX).unwrap();
}

#[test]
fn a_site_that_swaps_a_folder_for_a_link_takes_no_file_of_another_site_away() {
    const COUNT: usize = 5_000;
    let scratch = Scratch::new("files");
    let (folder, foreign) = two_sites(&scratch, COUNT);
    // the open folder stays the same one when the app gives it another name
    let own = theirs::Folder::open(&folder.path.join("2026")).unwrap();
    let app = Swapper::start(&folder.path.join("2026"), &foreign);
    let remove = |file: usize| remove(&folder, &format!("2026/{file}"), Was::File(12, 5), 10);
    // the first file stays for the end. With more tries than files, the later ones ask for those that were refused before
    let gone = Cell::new(0);
    for request in app.tries(COUNT, &gone) {
        let file = 1 + request % (COUNT - 1);
        let there = || own.look(file.to_string()).is_ok();
        let was_there = there();
        // Ok says also that there was no such file, which is so in the moment without a folder. What counts is that the file went.
        let _ = remove(file);
        gone.set(gone.get() + u64::from(was_there && !there()));
        assert!(foreign.join(file.to_string()).exists(), "request {request} took the file {file} of the other site away");
    }
    app.stop();
    remove(0).unwrap();
    assert!(!folder.path.join("2026/0").exists() && foreign.join("0").exists());
}

/// The other site has a file of another length, which no list of this one names.
#[test]
fn a_site_that_swaps_a_folder_for_a_link_sees_no_file_of_another_site_in_its_list() {
    let scratch = Scratch::new("files");
    let (folder, foreign) = two_sites(&scratch, 3);
    fs::write(foreign.join("letter"), "a letter of the other site").unwrap();
    let app = Swapper::start(&folder.path.join("2026"), &foreign);
    let own = Cell::new(0);
    for request in app.tries(5_000, &own) {
        let text = list(&folder).unwrap_or_default();
        assert!(!text.contains("letter"), "list {request} names the file of the other site: {text}");
        own.set(own.get() + u64::from(text.contains("2026/0")));
    }
    app.stop();
    let text = list(&folder).unwrap();
    assert!(text.contains("2026/0") && !text.contains("letter"), "{text}");
}

/// The runner once wrote down in the folder itself which folder it is. A site that put a link in the place of that note had the runner write to where
/// the link leads.
#[test]
fn a_link_with_the_name_of_a_note_of_the_runner_changes_no_file_of_another_site() {
    let scratch = Scratch::new("files");
    let (folder, foreign) = two_sites(&scratch, 1);
    std::os::unix::fs::symlink(foreign.join("0"), folder.path.join(".azrun-folder")).unwrap();
    let text = list(&folder).unwrap();
    assert_eq!((fs::read_to_string(foreign.join("0")).unwrap().as_str(), text.contains("azrun-folder")), ("of the other", false));
}

/// Opening a named pipe waits for whoever writes to it, and a site can make one with any name.
#[test]
fn a_named_pipe_holds_no_request() {
    let scratch = Scratch::new("files");
    let folder = folder(&scratch);
    for name in ["a.png", ".azrun-folder"] {
        azul_testroom::named_pipe(&folder.path.join(name));
    }
    let path = folder.path.clone();
    assert!(ends(move || assert!(open(&path, "a.png").is_none())), "a picture that is a pipe");
    assert!(ends(move || assert!(!list(&folder).unwrap().contains("a.png"))), "a list");
}

/// The app takes the folder away after it was opened, and puts a link to another one in its place.
#[test]
fn a_file_that_is_being_written_stays_in_the_folder_that_was_opened() {
    let scratch = Scratch::new("files");
    let (folder, foreign) = two_sites(&scratch, 1);
    let (at, name) = place(&folder, "2026/new", Folders::AsTheyAre).unwrap();
    fs::rename(folder.path.join("2026"), folder.path.join("moved")).unwrap();
    std::os::unix::fs::symlink(&foreign, folder.path.join("2026")).unwrap();
    at.new_file(name, 0o640).unwrap();
    assert!(folder.path.join("moved/new").is_file() && !foreign.join("new").exists());
    assert_eq!(place(&folder, "2026/new", Folders::Made).err().unwrap().status, 409, "the way goes through a link now");
}

#[test]
fn what_is_no_plain_file_of_the_folder_itself_is_not_opened() {
    let scratch = Scratch::new("files");
    let (folder, foreign) = two_sites(&scratch, 1);
    for (to, name) in [("2026/0", "file"), ("2026", "year"), (foreign.join("0").to_str().unwrap(), "out")] {
        std::os::unix::fs::symlink(to, folder.path.join(name)).unwrap();
    }
    assert!(open(&folder.path, "2026/0").is_some());
    for path in ["file", "year/0", "out", "2026", "none", "2026/none", "../other-site/2026/0"] {
        assert!(open(&folder.path, path).is_none(), "{path}");
    }
}
