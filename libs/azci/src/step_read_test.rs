//! What a job does to a name while azci reads it: links, pipes and folders that change places.

use super::*;
use crate::scratch::Scratch;

fn scratch(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/read-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    Scratch::new(folder.canonicalize().unwrap())
}

#[cfg(unix)]
pub(crate) fn pipe(at: &Path) {
    let name = std::ffi::CString::new(std::os::unix::ffi::OsStrExt::as_bytes(at.as_os_str())).unwrap();
    // SAFETY: a C string that lives through the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0, "{}", io::Error::last_os_error());
}

/// What the file of the person holds. The tests look for these words in all that azci keeps or hands on, and must not find them.
pub(crate) static OF_THE_PERSON: &str = "the key of the person";

/// Whether a file in a folder holds what is the person's.
pub(crate) fn has_the_key(at: &Path) -> bool {
    match fs::symlink_metadata(at) {
        Ok(meta) if meta.is_dir() => fs::read_dir(at).unwrap().any(|entry| has_the_key(&entry.unwrap().path())),
        Ok(meta) if meta.is_file() => fs::read(at).unwrap().windows(OF_THE_PERSON.len()).any(|part| part == OF_THE_PERSON.as_bytes()),
        _ => false,
    }
}

/// Runs `read` again and again while a thread changes `in/file` below `work`: a file, a link to a file out of it, a pipe, and the folder `in`
/// itself is a link to a folder with the same names for a while. `read` gets the number of its turn. The test is red when one turn does not end.
#[cfg(unix)]
pub(crate) fn while_it_changes(work: &Path, outside: &Path, read: impl Fn(usize) + Send + 'static) {
    use std::{os::unix::fs::symlink, sync::{atomic::{AtomicBool, Ordering}, mpsc, Arc}, time::{Duration, Instant}};
    fs::create_dir_all(work.join("in")).unwrap();
    fs::write(work.join("in/file"), "mine").unwrap();
    fs::write(outside.join("file"), OF_THE_PERSON).unwrap();
    let over = Arc::new(AtomicBool::new(false));
    let changes = std::thread::spawn({
        let (over, work, outside) = (over.clone(), work.to_path_buf(), outside.canonicalize().unwrap());
        move || {
            let (new, file, folder, aside) = (work.join("new"), work.join("in/file"), work.join("in"), work.join("aside"));
            while !over.load(Ordering::Relaxed) {
                symlink(outside.join("file"), &new).unwrap();
                fs::rename(&new, &file).unwrap();
                pipe(&new);
                fs::rename(&new, &file).unwrap();
                fs::write(&new, "mine").unwrap();
                fs::rename(&new, &file).unwrap();
                fs::rename(&folder, &aside).unwrap();
                symlink(&outside, &folder).unwrap();
                fs::remove_file(&folder).unwrap();
                fs::rename(&aside, &folder).unwrap();
            }
        }
    });
    let (said, heard) = mpsc::channel();
    let reads = std::thread::spawn(move || {
        let until = Instant::now() + Duration::from_secs(3);
        let mut turn = 0;
        while Instant::now() < until {
            read(turn);
            turn += 1;
            if said.send(()).is_err() {
                return;
            }
        }
    });
    let ended = loop {
        match heard.recv_timeout(Duration::from_secs(20)) {
            Ok(()) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break true,
            Err(mpsc::RecvTimeoutError::Timeout) => break false,
        }
    };
    over.store(true, Ordering::Relaxed);
    changes.join().unwrap();
    assert!(ended, "a turn did not come to its end: a pipe held it");
    reads.join().unwrap();
}

#[cfg(unix)]
#[test]
fn what_stands_at_a_name_is_told_and_no_link_and_no_pipe_is_opened() {
    let (work, outside) = (scratch("stands"), scratch("stands-outside"));
    fs::create_dir_all(work.join("a/b")).unwrap();
    fs::write(work.join("a/b/file"), "text").unwrap();
    fs::write(outside.join("file"), OF_THE_PERSON).unwrap();
    std::os::unix::fs::symlink(&*outside, work.join("a/away")).unwrap();
    pipe(&work.join("a/pipe"));
    // the name of a socket is short
    let _socket = std::os::unix::net::UnixListener::bind(work.join("s")).unwrap();
    assert_eq!(file(&work, "a/./b//file").unwrap().text(9).unwrap(), "text");
    assert!(matches!(below(&work, "a/b").unwrap(), Stands::Folder(_)) && matches!(below(&work, "").unwrap(), Stands::Folder(_)));
    assert!(matches!(below(&work, "a/away").unwrap(), Stands::Link(target) if target == **outside));
    for gone in ["x", "x/y", "a/b/file/x"] {
        assert!(matches!(below(&work, gone).unwrap(), Stands::Nothing), "{gone}");
    }
    for (path, says) in [("a/away/file", "a/away is a link"), ("a/../a/b/file", "no plain name")] {
        let why = below(&work, path).map(|_| ()).unwrap_err();
        assert!(why.contains(says), "{path}: {why}");
    }
    assert!(matches!(below(&work, "a/pipe").unwrap(), Stands::Other(shown) if shown == Path::new("a/pipe")));
    assert!(matches!(below(&work, "s").unwrap(), Stands::Other(_)));
    // the folder of the job itself, put out of its place
    std::os::unix::fs::symlink(&*outside, work.join("moved")).unwrap();
    assert!(below(&work.join("moved"), "file").is_err() && remove_below(&work.join("moved"), "file").is_err());
    let Stands::Folder(folder) = below(&work, "a").unwrap() else { panic!("a is a folder") };
    assert_eq!(folder.names().unwrap(), ["away", "b", "pipe"]);
    assert_eq!(folder.names().unwrap().len(), 3, "the second listing begins at the top again");
    // through a link that stays inside it is read, and not through the other one
    std::os::unix::fs::symlink("a/b", work.join("inner")).unwrap();
    assert_eq!(text_inside(&work, "inner/file", 9).as_deref(), Some("text"));
    assert_eq!(text_inside(&work, "a/away/file", 99), None);
}

#[cfg(unix)]
#[test]
fn a_folder_goes_with_everything_in_it_and_what_a_link_names_stays() {
    let (work, outside) = (scratch("remove"), scratch("remove-outside"));
    fs::create_dir_all(work.join("a/b/c")).unwrap();
    fs::write(work.join("a/b/file"), "x").unwrap();
    fs::write(outside.join("file"), "kept").unwrap();
    std::os::unix::fs::symlink(&*outside, work.join("a/b/away")).unwrap();
    std::os::unix::fs::symlink(&*outside, work.join("way")).unwrap();
    assert!(remove_below(&work, "way/file").unwrap_err().contains("way is a link"));
    remove_below(&work, "a").unwrap();
    remove_below(&work, "a").unwrap();
    assert!(!work.join("a").exists() && outside.join("file").exists());
    assert!(remove_below(&work, ".").is_err());
}

#[test]
fn a_file_that_grows_is_copied_as_long_as_it_was_and_takes_that_room() {
    let work = scratch("grows");
    fs::write(work.join("log"), "12345").unwrap();
    let open = file(&work, "log").unwrap();
    fs::write(work.join("log"), "1234567890").unwrap();
    let mut room = 6;
    open.copy_to(&work.join("copy"), &mut room).unwrap();
    assert_eq!((fs::read_to_string(work.join("copy")).unwrap().as_str(), room), ("12345", 1));
    assert!(file(&work, "log").unwrap().copy_to(&work.join("two"), &mut room).unwrap_err().contains("too big"));
    assert!(!work.join("two").exists());
}

/// A junction needs no right that a job does not have.
#[cfg(windows)]
pub(crate) fn junction(at: &Path, to: &Path) {
    let plain = |path: &Path| path.display().to_string().trim_start_matches(r"\\?\").replace('/', "\\");
    let made = std::process::Command::new("cmd").args(["/d", "/c", "mklink", "/J", &plain(at), &plain(to)]).output().unwrap();
    assert!(made.status.success(), "{made:?}");
}

#[cfg(windows)]
#[test]
fn a_junction_is_a_link_and_leads_nowhere() {
    let (work, outside) = (scratch("junction"), scratch("junction-outside"));
    fs::write(outside.join("node.key"), OF_THE_PERSON).unwrap();
    fs::create_dir_all(work.join("job/in")).unwrap();
    fs::write(work.join("job/in/file"), "mine").unwrap();
    junction(&work.join("job/way"), &outside);
    let job = work.join("job");
    assert!(matches!(below(&job, "way").unwrap(), Stands::Link(to) if to.ends_with(outside.file_name().unwrap())));
    assert!(file(&job, "way/node.key").unwrap_err().contains("is a link"));
    assert_eq!(file(&job, "in/file").unwrap().text(100).unwrap(), "mine");
    // another stream of a file, and a way up
    assert!(file(&job, "in/file:other").is_err() && file(&job, "../job/in/file").is_err() && file(&job, "in\\file").is_err());
    // the folder of the job itself
    junction(&work.join("moved"), &outside);
    assert!(below(&work.join("moved"), "node.key").err().unwrap().contains("is a link"));
    // a removal takes the junction itself and leaves the folder that it leads to
    remove_below(&work, "job").unwrap();
    assert!(!work.join("job").exists() && outside.join("node.key").is_file());
}

#[cfg(windows)]
#[test]
fn all_names_of_a_large_folder_are_listed() {
    let work = scratch("names");
    let mut want: Vec<OsString> = (0..3000).map(|n| OsString::from(format!("{n:04}-a-name-of-some-length"))).collect();
    for name in &want {
        fs::write(work.join(name), "").unwrap();
    }
    want.sort_unstable();
    let Stands::Folder(folder) = below(&work, "").unwrap() else { panic!("no folder") };
    assert_eq!(folder.names().unwrap(), want);
}
