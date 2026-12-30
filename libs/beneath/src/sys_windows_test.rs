//! A service works in the folder of a program that it does not trust, on Windows. `theirs_test.rs` has the same for Unix.
//!
//! No test starts a program or needs a right that a usual user does not have: the junctions are made by the calls that `mklink /J` uses.

use std::{
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
    ptr,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

use azul_testroom::Room as TempDir;

use windows_sys::Win32::{
    Foundation::{GetHandleInformation, HANDLE_FLAG_INHERIT},
    System::{
        Ioctl::{FSCTL_SET_EXTERNAL_BACKING, FSCTL_SET_REPARSE_POINT},
        IO::DeviceIoControl,
    },
};

use super::{win, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, JUNCTION};
use crate::{
    theirs::{Cleared, Folder, Refused, Stands, Step},
    Foreign, Kind, Modes, Rel, Walked, Who,
};

/// The folder `own` with the folder `sub` in it, and the folder `other`. Each has a file `a` that says whose it is.
fn two(what: &str) -> (TempDir, Folder) {
    let dir = TempDir::new(what);
    for (at, text) in [("own\\sub", "own"), ("other", "other")] {
        fs::create_dir_all(dir.path().join(at)).unwrap();
        fs::write(dir.path().join(at).join("a"), text).unwrap();
    }
    let own = Folder::open(&dir.path().join("own")).unwrap();
    (dir, own)
}

fn control(file: &File, code: u32, bytes: &[u8]) -> io::Result<()> {
    let mut length = 0;
    // SAFETY: the handle is open, and the bytes live until the call returns.
    if unsafe { DeviceIoControl(file.as_raw_handle(), code, bytes.as_ptr().cast(), bytes.len() as u32, ptr::null_mut(), 0, &raw mut length, ptr::null_mut()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Makes a junction to the folder `to` out of the empty folder `at`.
fn turn(at: &Path, to: &Path) -> io::Result<()> {
    let shown: Vec<u8> = to.as_os_str().encode_wide().flat_map(u16::to_le_bytes).collect();
    let real: Vec<u8> = OsStr::new("\\??\\").encode_wide().flat_map(u16::to_le_bytes).chain(shown.iter().copied()).collect();
    // the places and lengths of the two names, then the names, each with a zero at its end
    let mut inner = Vec::new();
    for number in [0, real.len(), real.len() + 2, shown.len()] {
        inner.extend((number as u16).to_le_bytes());
    }
    inner.extend(real.iter().chain(&[0, 0]).chain(&shown).chain(&[0, 0]));
    let mut bytes = JUNCTION.to_le_bytes().to_vec();
    bytes.extend((inner.len() as u16).to_le_bytes());
    bytes.extend([0, 0]);
    bytes.extend(inner);
    let folder = OpenOptions::new().write(true).custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).open(at)?;
    control(&folder, FSCTL_SET_REPARSE_POINT, &bytes)
}

fn junction(at: &Path, to: &Path) {
    fs::create_dir(at).unwrap();
    turn(at, to).unwrap();
    assert!(fs::read_dir(at).unwrap().count() > 0, "the junction leads to the other folder");
}

/// The other folder has its one file, with its text.
fn untouched(dir: &TempDir) -> bool {
    let other = dir.path().join("other");
    fs::read_dir(&other).unwrap().count() == 1 && fs::read(other.join("a")).unwrap() == b"other"
}

fn text(folder: &Folder, name: &str) -> String {
    let mut text = String::new();
    folder.read(name).unwrap().0.read_to_string(&mut text).unwrap();
    text
}

fn put(folder: &Folder, name: &str, text: &str) {
    folder.new_file(name, 0o600).unwrap().write_all(text.as_bytes()).unwrap();
}

#[test]
fn no_step_goes_through_a_junction() {
    let (dir, own) = two("win-junction");
    junction(&dir.path().join("own\\way"), &dir.path().join("other"));
    assert_eq!(own.look("way").unwrap().kind, Kind::Link);
    assert_eq!(own.link_text(OsStr::new("way")).unwrap(), dir.path().join("other"));
    assert!(own.link_text(OsStr::new("sub")).is_err(), "a folder has no such text");
    assert!(matches!(own.folder("way"), Err(Refused::Another)));
    assert!(matches!(own.folder_made("way", 0o750), Err(Refused::Another)));
    assert!(matches!(own.below(["way", "a"]), Err(Refused::Another)));
    assert!(matches!(own.below(["sub", "a"]), Err(Refused::Another)), "a file is no folder");
    assert!(matches!(own.read("way"), Err(Refused::Another)));
    assert!(matches!(own.read("sub"), Err(Refused::Another)), "a folder is no file");
    assert!(matches!(own.new_file("way", 0o640), Err(Refused::Taken)));
    assert!(matches!(own.new_file("sub", 0o640), Err(Refused::Taken)));
    assert!(matches!(own.remove_folder("way"), Err(Refused::Another)));
    assert!(matches!(Folder::open_itself(&dir.path().join("own\\way")), Err(Refused::Another)));
    let mut walk = own.walk(100).unwrap();
    let mut found = Vec::new();
    while let Some(step) = walk.step() {
        let Step::Entry(entry) = step else { panic!("{step:?}") };
        found.push(format!("{} {:?}", entry.path.display(), entry.stat.kind));
    }
    found.sort();
    assert_eq!(found, ["sub Dir", "sub\\a File", "way Link"]);
    // the junction itself is moved and removed, and not what it leads to
    own.rename("way", &own, "moved").unwrap();
    own.remove_file("moved").unwrap();
    assert!(matches!(own.look("moved"), Err(Refused::Missing)));
    assert!(untouched(&dir));
}

#[test]
fn what_stands_at_a_name_is_opened_in_one_step_and_no_junction_is_gone_through() {
    let (dir, own) = two("win-stands");
    junction(&dir.path().join("own\\way"), &dir.path().join("other"));
    let Ok(Stands::Folder(sub)) = own.stands("sub") else { panic!("{:?}", own.stands("sub")) };
    let Ok(Stands::File(mut file, stat)) = sub.stands("a") else { panic!("{:?}", sub.stands("a")) };
    let mut text = String::new();
    file.read_to_string(&mut text).unwrap();
    assert_eq!((text.as_str(), stat.kind), ("own", Kind::File));
    assert!(matches!(own.stands("way"), Ok(Stands::Link(to)) if to == dir.path().join("other")));
    assert!(matches!(own.stands("gone"), Err(Refused::Missing)));
    assert!(matches!(own.stands("sub\\a"), Err(Refused::NoName)));
}

/// A call of Windows that renames to `way\new` goes through the junction `way`. So a target with a separator in it does not get that far.
#[test]
fn only_one_name_is_a_step_and_only_a_usual_one_is_made() {
    let (dir, own) = two("win-names");
    junction(&dir.path().join("own\\way"), &dir.path().join("other"));
    put(&own, "part", "text");
    for name in ["", ".", "..", "way\\new", "way/new", "..\\other\\new", "sub:x", "a\0b"] {
        assert!(matches!(own.read(name), Err(Refused::NoName)), "{name:?}");
        assert!(matches!(own.rename("part", &own, name), Err(Refused::NoName)), "{name:?}");
    }
    for name in ["NUL", "con", "COM1", "nul.txt", "end.", "end ", "a?b", "a*b", "a\u{1}b"] {
        assert!(matches!(own.new_file(name, 0o600), Err(Refused::NoName)), "{name:?}");
        assert!(matches!(own.folder_made(name, 0o700), Err(Refused::NoName | Refused::Io(_))), "{name:?}");
        assert!(matches!(own.rename("part", &own, name), Err(Refused::NoName)), "{name:?}");
        assert!(matches!(own.rename_to_free("part", &own, name), Err(Refused::NoName)), "{name:?}");
    }
    let mut names = own.names(100).unwrap().names;
    names.sort();
    assert_eq!(names, ["part", "sub", "way"]);
    assert!(untouched(&dir));
}

#[test]
fn a_file_is_made_moved_read_and_taken_away() {
    let (_dir, own) = two("win-file");
    let deep = own.below_made(["x", "y"], 0o750).unwrap();
    put(&own, "part", "text");
    own.rename("part", &deep, "whole").unwrap();
    assert_eq!(text(&own.below(["x", "y"]).unwrap(), "whole"), "text");
    put(&own, "part", "a new text");
    assert!(matches!(own.rename_to_free("part", &deep, "whole"), Err(Refused::Taken)));
    assert_eq!(text(&deep, "whole"), "text", "a name that is taken stays");
    own.rename("part", &deep, "whole").unwrap();
    assert_eq!(text(&deep, "whole"), "a new text");
    own.rename_to_free("sub", &deep, "sub").unwrap();
    assert_eq!(text(&deep.folder("sub").unwrap(), "a"), "own", "a folder moves with what is in it");
    assert!(matches!(own.remove_folder("x"), Err(Refused::Taken)), "a folder with something in it stays");
    assert!(matches!(own.look("part"), Err(Refused::Missing)));
}

/// What stands at the target of a rename: a read-only file, one that is open elsewhere, a folder, a junction.
#[test]
fn a_rename_replaces_a_file_or_a_junction_and_no_folder() {
    let (dir, own) = two("win-replace");
    let at = |name: &str| dir.path().join("own").join(name);
    put(&own, "closed", "old");
    let mut rights = fs::metadata(at("closed")).unwrap().permissions();
    rights.set_readonly(true);
    fs::set_permissions(at("closed"), rights).unwrap();
    put(&own, "part", "new");
    own.rename("part", &own, "closed").unwrap();
    assert_eq!(text(&own, "closed"), "new");

    let mut reader = File::open(at("closed")).unwrap();
    put(&own, "part", "newer");
    own.rename("part", &own, "closed").unwrap();
    let mut old = String::new();
    reader.read_to_string(&mut old).unwrap();
    assert_eq!((old.as_str(), text(&own, "closed").as_str()), ("new", "newer"), "who has it open reads the old text to its end");

    put(&own, "part", "newest");
    let alone = OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(at("closed")).unwrap();
    assert!(matches!(own.rename("part", &own, "closed"), Err(Refused::HeldOpen)));
    drop(alone);
    assert_eq!(text(&own, "closed"), "newer");

    assert!(matches!(own.rename("part", &own, "sub"), Err(Refused::Another)));
    fs::create_dir(at("empty")).unwrap();
    assert!(matches!(own.rename("part", &own, "empty"), Err(Refused::Another)), "an empty folder is a folder too");
    assert!(matches!(own.rename_to_free("part", &own, "sub"), Err(Refused::Taken)));
    assert_eq!(text(&own.folder("sub").unwrap(), "a"), "own");

    junction(&at("way"), &dir.path().join("other"));
    assert!(matches!(own.rename_to_free("part", &own, "way"), Err(Refused::Taken)));
    own.rename("part", &own, "way").unwrap();
    assert_eq!((own.look("way").unwrap().kind, text(&own, "way").as_str()), (Kind::File, "newest"));
    assert!(untouched(&dir));
}

/// A program can make a junction out of an empty folder that the service has open already. The open folder stays the one that it was.
#[test]
fn an_open_folder_that_becomes_a_junction_leads_nowhere_else() {
    let (dir, own) = two("win-turned");
    let later = own.folder_made("later", 0o700).unwrap();
    put(&own, "part", "text");
    turn(&dir.path().join("own\\later"), &dir.path().join("other")).unwrap();
    assert_eq!(fs::read(dir.path().join("own\\later\\a")).unwrap(), b"other", "by its path it leads to the other folder now");
    println!("new file: {:?}", later.new_file("x", 0o600).map(drop));
    println!("new folder: {:?}", later.folder_made("y", 0o700).map(drop));
    println!("rename into it: {:?}", own.rename("part", &later, "z"));
    println!("rename over the file of the other: {:?}", own.rename("part", &later, "a"));
    println!("remove: {:?}", later.remove_file("a"));
    println!("read: {:?}", later.read("a").map(drop));
    println!("names: {:?}", later.names(10));
    assert!(untouched(&dir));
    assert!(later.read("a").is_err());
    if let Ok(names) = later.names(10) {
        assert!(!names.names.iter().any(|name| name == "a"), "{names:?}");
    }
}

/// While the program swaps the folder `sub` for a junction, a read gives its own file or none, and a file is made in its own folder or not at all.
#[test]
fn a_folder_that_is_swapped_for_a_junction_leads_nowhere_else() {
    let (dir, own) = two("win-swap");
    let at = |name: &str| dir.path().join("own").join(name);
    junction(&at("link"), &dir.path().join("other"));
    let (stop, swapped) = (AtomicBool::new(false), AtomicBool::new(false));
    let (mut read, mut foreign, mut made, mut rounds) = (0, 0, 0, 0);
    thread::scope(|scope| {
        let swaps = scope.spawn(|| {
            let mut swaps = 0;
            while !stop.load(Ordering::Relaxed) {
                for (from, to) in [("sub", "aside"), ("link", "sub"), ("sub", "link"), ("aside", "sub")] {
                    // Windows does not rename a folder while something in it is open
                    let began = Instant::now();
                    while let Err(why) = fs::rename(at(from), at(to)) {
                        assert!(began.elapsed() < Duration::from_secs(20), "{from} to {to}: {why}");
                        thread::yield_now();
                    }
                    swaps += 1;
                }
                swapped.store(true, Ordering::Relaxed);
            }
            swaps
        });
        // most rounds meet the moment when the folder has no name, so they are counted until enough of them did something
        while rounds < 5_000 || ((read <= 100 || made <= 100 || !swapped.load(Ordering::Relaxed)) && rounds < 1_000_000) {
            rounds += 1;
            let Ok(sub) = own.below(["sub"]) else { continue };
            if let Ok((mut file, _)) = sub.read("a") {
                let mut text = String::new();
                if file.read_to_string(&mut text).is_ok() {
                    read += 1;
                    foreign += usize::from(text != "own");
                }
            }
            if sub.new_file("made", 0o600).map(drop).is_ok() {
                made += 1;
            }
            let _ = sub.remove_file("made");
        }
        // The other thread ends before a failure is told, or the scope would wait for it.
        stop.store(true, Ordering::Relaxed);
        println!("{rounds} rounds, {read} read, {made} made, {foreign} of the other, {} swaps", swaps.join().unwrap());
    });
    assert!(read > 100 && made > 100 && foreign == 0, "{read} read, {made} made, {foreign} of the other");
    assert!(untouched(&dir));
}

/// Two listings of one folder at the same time each give all names. A copy of the handle would share the place in the folder.
#[test]
fn a_folder_that_is_opened_again_has_a_place_of_its_own() {
    let (_dir, own) = two("win-again");
    let many = own.folder_made("many", 0o700).unwrap();
    // more names than one call gives
    for number in 0..1_500 {
        many.new_file(format!("{number:060}"), 0o600).unwrap();
    }
    thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                for _ in 0..30 {
                    let names = many.names(usize::MAX).unwrap();
                    assert_eq!((names.names.len(), names.all), (1_500, true));
                }
            });
        }
    });
    let few = many.names(3).unwrap();
    assert_eq!((few.names.len(), few.all), (3, false));
}

#[test]
fn no_program_that_is_started_gets_a_handle() {
    let (dir, _own) = two("win-handles");
    let folder = super::open_dir_path(&dir.path().join("own")).unwrap();
    fs::write(dir.path().join("own\\file"), "text").unwrap();
    let handles = [
        super::open_dir_itself(&dir.path().join("own")).unwrap(),
        super::step(&folder, OsStr::new("file"), super::FILE_GENERIC_READ, super::FILE_OPEN, 0).unwrap(),
        super::step(&folder, OsStr::new("made"), super::FILE_GENERIC_WRITE, super::FILE_CREATE, super::FILE_NON_DIRECTORY_FILE).unwrap(),
        super::step(&folder, OsStr::new("folder"), super::FILE_GENERIC_READ, super::FILE_CREATE, super::FILE_DIRECTORY_FILE).unwrap(),
        super::open_again(&folder).unwrap(),
        folder,
    ];
    for (number, file) in handles.iter().enumerate() {
        let mut flags = HANDLE_FLAG_INHERIT;
        // SAFETY: the handle is open.
        assert_ne!(unsafe { GetHandleInformation(file.as_raw_handle(), &raw mut flags) }, 0);
        assert_eq!(flags & HANDLE_FLAG_INHERIT, 0, "{number}");
    }
}

/// A file that Windows itself has compressed (`compact /exe`) gives its real text, or it is refused where Windows shows it as something else.
#[test]
fn a_file_that_windows_has_compressed_gives_no_wrong_bytes() {
    let (dir, own) = two("win-packed");
    let real = "a text that is easy to compress ".repeat(4_000);
    let at = dir.path().join("own\\packed");
    fs::write(&at, &real).unwrap();
    // WOF_EXTERNAL_INFO (version 1, provider 2: a file by itself) and FILE_PROVIDER_EXTERNAL_INFO_V1 (version 1, algorithm 0: XPRESS4K, no flags)
    let how: Vec<u8> = [1u32, 2, 1, 0, 0].into_iter().flat_map(u32::to_le_bytes).collect();
    let packed = control(&OpenOptions::new().read(true).write(true).open(&at).unwrap(), FSCTL_SET_EXTERNAL_BACKING, &how);
    println!("compressed by Windows: {packed:?}, by its path it is right: {}", fs::read(&at).unwrap() == real.as_bytes());
    let folder = super::open_dir_path(&dir.path().join("own")).unwrap();
    let mut itself = super::step(&folder, OsStr::new("packed"), super::FILE_GENERIC_READ, super::FILE_OPEN, 0).unwrap();
    let mut raw = Vec::new();
    let read = itself.read_to_end(&mut raw);
    println!("opened itself: win::fstat {:?}, fstat {:?}", win::fstat(&itself), super::fstat(&itself));
    println!("its bytes: {read:?}, right: {}", raw == real.as_bytes());
    match own.read("packed") {
        Ok((mut file, stat)) => {
            let mut text = String::new();
            file.read_to_string(&mut text).unwrap();
            assert!(text == real && stat.size == real.len() as u64);
        }
        Err(Refused::Another) => {}
        Err(refused) => panic!("{refused}"),
    }
    own.remove_file("packed").unwrap();
}

/// The same through the types that the rest of the code uses.
#[test]
fn a_job_does_not_lead_a_copy_out_of_its_folder() {
    let (dir, _own) = two("win-foreign");
    junction(&dir.path().join("own\\reports"), &dir.path().join("other"));
    let job = Foreign::open(&dir.path().join("own"), Who::Job).unwrap();
    let modes = Modes { file: 0o644, folders: 0o755 };
    let rel = |text: &str| Rel::parse(text).unwrap();
    assert!(job.write(&rel("reports/new.txt"), &mut "text".as_bytes(), modes).is_err());
    assert!(job.write(&rel("reports/a"), &mut "text".as_bytes(), modes).is_err());
    assert!(job.read(&rel("reports/a")).is_err());
    assert_eq!(job.write(&rel("sub/deep/new.txt"), &mut "text".as_bytes(), modes).unwrap(), 4);
    assert_eq!(fs::read(dir.path().join("own\\sub\\deep\\new.txt")).unwrap(), b"text");
    job.write(&rel("reports"), &mut "a file now".as_bytes(), modes).unwrap();
    assert_eq!(fs::read(dir.path().join("own\\reports")).unwrap(), b"a file now");
    assert_eq!(job.clear(&rel("sub"), 100).unwrap(), Cleared::All);
    assert!(!dir.path().join("own\\sub").exists());
    assert!(untouched(&dir));
}

/// A job can make such files with `\\?\` before the path. No call here makes one, a walk names each in one line, and they go away with their folder.
#[test]
fn a_file_with_a_name_that_windows_reads_otherwise_is_left_out_and_can_be_taken_away() {
    let (dir, own) = two("win-names");
    let sub = dir.path().join("own\\sub");
    for name in ["end.", "NUL", "aux.txt"] {
        fs::write(format!("\\\\?\\{}\\{name}", sub.display()), "x").unwrap();
    }
    let job = Foreign::open(&dir.path().join("own"), Who::Job).unwrap();
    let (mut found, mut left_out) = (Vec::new(), Vec::new());
    for step in job.walk(100, None).unwrap() {
        match step {
            Walked::Entry(at, _) => found.push(at.to_string()),
            Walked::LeftOut(left) => left_out.push(left.at),
            Walked::TooMany => panic!("fewer than 100"),
        }
    }
    found.sort();
    left_out.sort();
    assert_eq!(found, ["sub", "sub/a"]);
    assert_eq!(left_out.len(), 3, "{left_out:?}");
    // one step below, a service reads and removes such a file from its open folder
    let folder = own.folder(OsStr::new("sub")).unwrap();
    assert_eq!(text(&folder, "end."), "x");
    folder.remove_file(OsStr::new("end.")).unwrap();
    // the last two go with everything in the folder, and the folder stays
    assert_eq!(job.folder(&Rel::parse("sub").unwrap()).unwrap().empty(100).unwrap(), Cleared::All);
    assert_eq!(fs::read_dir(&sub).unwrap().count(), 0);
}
