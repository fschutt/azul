use std::{
    io::Read,
    os::unix::fs::symlink,
    sync::atomic::{AtomicBool, Ordering},
    thread,
};

use super::*;
use crate::testkit::Scratch;

/// An app that puts a link to a secret in the place of a file and takes it away again, as fast as it can, while a visitor asks for the file 10,000 times.
/// The same with the folder of the file.
#[test]
fn a_link_that_comes_while_we_look_never_gives_what_it_leads_to() {
    for what in ["a.txt", "folder"] {
        let scratch = Scratch::new("inside");
        let (base, secret) = (scratch.path().join("uploads"), scratch.path().join("secret"));
        for folder in [&base.join("folder"), &secret] {
            fs::create_dir_all(folder).unwrap();
        }
        fs::write(secret.join("a.txt"), "secret").unwrap();
        fs::write(base.join("folder/a.txt"), "mine").unwrap();
        fs::write(base.join("a.txt"), "mine").unwrap();
        let end = AtomicBool::new(false);
        let (mut mine, mut none) = (0, 0);
        thread::scope(|scope| {
            scope.spawn(|| {
                let (at, aside, link) = (base.join(what), base.join("aside"), base.join("link"));
                let to = if what == "folder" { secret.clone() } else { secret.join("a.txt") };
                while !end.load(Ordering::Relaxed) {
                    symlink(&to, &link).unwrap();
                    fs::rename(&at, &aside).unwrap();
                    fs::rename(&link, &at).unwrap();
                    fs::remove_file(&at).unwrap();
                    fs::rename(&aside, &at).unwrap();
                }
            });
            let path = if what == "folder" { "folder/a.txt" } else { "a.txt" };
            let mut secrets = 0;
            for _ in 0..10_000 {
                let mut text = String::new();
                match open(&base, path) {
                    Some((mut file, _)) => file.read_to_string(&mut text).map(|_| ()).unwrap(),
                    None => none += 1,
                }
                mine += usize::from(text == "mine");
                secrets += usize::from(text == "secret");
            }
            end.store(true, Ordering::Relaxed);
            assert_eq!(secrets, 0, "{what}: of 10000 looks");
        });
        // Else nothing was tried here.
        assert!(mine > 100 && none > 100, "{what}: {mine} {none}");
    }
}

#[test]
fn a_link_inside_the_folder_leads_to_its_file_and_a_pipe_or_a_folder_is_none() {
    let scratch = Scratch::new("inside");
    let base = scratch.path().join("uploads");
    fs::create_dir_all(base.join("2026")).unwrap();
    fs::write(base.join("2026/a.txt"), "mine").unwrap();
    symlink("2026/a.txt", base.join("newest")).unwrap();
    symlink("2026", base.join("year")).unwrap();
    symlink("/etc/passwd", base.join("out")).unwrap();
    assert!(std::process::Command::new("mkfifo").arg(base.join("pipe")).status().unwrap().success());
    for path in ["2026/a.txt", "newest", "year/a.txt"] {
        assert_eq!(open(&base, path).unwrap().1.len(), 4, "{path}");
    }
    for path in ["out", "pipe", "2026", "none", "../uploads/none", "2026/../../secret", ""] {
        assert!(open(&base, path).is_none(), "{path}");
    }
}

/// The app moves the folder away after it was opened, and puts a link to another one in its place.
#[cfg(target_os = "linux")]
#[test]
fn a_name_that_is_held_stays_in_its_folder() {
    let scratch = Scratch::new("inside");
    let (base, other) = (scratch.path().join("uploads"), scratch.path().join("other"));
    fs::create_dir_all(base.join("a/b")).unwrap();
    fs::create_dir_all(other.join("b")).unwrap();
    let held = Held::new(&base, Path::new("a/b"), "x").unwrap();
    fs::rename(base.join("a"), base.join("moved")).unwrap();
    symlink(&other, base.join("a")).unwrap();
    fs::write(held.path(), "x").unwrap();
    assert!(base.join("moved/b/x").is_file() && !other.join("b/x").exists());
    assert!(Held::new(&base, Path::new("a/b"), "x").is_err(), "the way goes through a link now");
}
