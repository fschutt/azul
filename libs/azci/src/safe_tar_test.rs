use std::{fs, path::PathBuf};

use tar::{Builder, EntryType, Header};

use super::*;
use crate::scratch::Scratch;

fn scratch(name: &str) -> Scratch {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target").join(format!("azci-safe-tar-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    Scratch::new(path)
}

/// One entry written by hand: the name, the kind and the link text go into the header as they are, so that a name that the
/// builder refuses can be in the stream. A link text over the 100 bytes of the header goes into the stream as the GNU long link
/// record of the builder; the name of such an entry is a plain name.
fn entry(builder: &mut Builder<Vec<u8>>, name: &str, kind: EntryType, link: Option<&str>, mode: u32, data: &[u8]) {
    assert!(name.len() <= 100, "the name of an entry of this helper fits the header: {name}");
    let mut header = Header::new_gnu();
    let long_link = link.filter(|text| text.len() > 100);
    {
        let gnu = header.as_gnu_mut().unwrap();
        gnu.name[..name.len()].copy_from_slice(name.as_bytes());
        if let Some(link) = link.filter(|text| text.len() <= 100) {
            gnu.linkname[..link.len()].copy_from_slice(link.as_bytes());
        }
        if kind == EntryType::GNUSparse {
            // a sparse member as GNU tar writes it: the real size of the file is an octal number
            gnu.realsize.copy_from_slice(b"00000000000\0");
        }
    }
    header.set_entry_type(kind);
    header.set_size(data.len() as u64);
    header.set_mode(mode);
    if let Some(text) = long_link {
        assert!(data.is_empty(), "the entry of a link carries an empty body");
        builder.append_link(&mut header, name, text).unwrap();
        return;
    }
    header.set_cksum();
    builder.append(&header, data).unwrap();
}

fn stream(build: impl FnOnce(&mut Builder<Vec<u8>>)) -> Vec<u8> {
    let mut builder = Builder::new(Vec::new());
    build(&mut builder);
    builder.into_inner().unwrap()
}

#[cfg(unix)]
fn mode_of(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[cfg(unix)]
#[test]
fn a_stream_of_folders_files_and_a_link_inside_comes_out_with_the_modes_under_the_mask() {
    let bytes = stream(|b| {
        entry(b, "src/", EntryType::Directory, None, 0o755, b"");
        entry(b, "src/main.rs", EntryType::Regular, None, 0o644, b"fn main() {}");
        entry(b, "run.sh", EntryType::Regular, None, 0o755, b"echo");
        entry(b, "src/again", EntryType::Symlink, Some("main.rs"), 0o777, b"");
        entry(b, "deep/er/file.txt", EntryType::Regular, None, 0o664, b"deep");
        entry(b, "src/hard", EntryType::Link, Some("run.sh"), 0o755, b"");
    });
    let to = scratch("inside");
    let done = unpack(&bytes[..], &to, 0o022, Limits::default()).unwrap();
    assert_eq!(done.entries, 6);
    assert_eq!(done.bytes, 12 + 4 + 4);
    assert_eq!(fs::read_to_string(to.join("src/main.rs")).unwrap(), "fn main() {}");
    assert_eq!(fs::read_to_string(to.join("deep/er/file.txt")).unwrap(), "deep");
    assert_eq!(mode_of(&to.join("run.sh")), 0o755);
    assert_eq!(mode_of(&to.join("src/main.rs")), 0o644);
    assert_eq!(mode_of(&to.join("deep/er/file.txt")), 0o644, "the umask takes the group write bit of the entry");
    assert_eq!(mode_of(&to.join("deep/er")), 0o755);
    assert_eq!(fs::read_link(to.join("src/again")).unwrap(), PathBuf::from("main.rs"));
    assert_eq!(fs::read_to_string(to.join("src/hard")).unwrap(), "echo");
    let closed = scratch("inside-closed");
    unpack(&bytes[..], &closed, 0o077, Limits::default()).unwrap();
    assert_eq!(mode_of(&closed.join("run.sh")), 0o700);
    assert_eq!(mode_of(&closed.join("src/main.rs")), 0o600);
    assert_eq!(mode_of(&closed.join("deep")), 0o700);
}

#[cfg(unix)]
#[test]
fn a_link_that_points_out_of_the_folder_is_refused_by_the_name_of_the_entry() {
    for (name, target) in [("l", "../x"), ("l", ".."), ("a/l", "../../x"), ("l", "/etc/hostname"), ("l", "a/../.."), ("l", "a/.."), ("l", "")] {
        let bytes = stream(|b| entry(b, name, EntryType::Symlink, Some(target), 0o777, b""));
        let to = scratch("link-out");
        let error = unpack(&bytes[..], &to, 0o022, Limits::default()).unwrap_err();
        let named = error.starts_with(&format!("{name}: "));
        assert!(named && (error.contains("the link points out of the folder") || error.contains("target of the link is missing")), "{name} -> {target:?}: {error}");
        assert!(fs::symlink_metadata(to.join(name)).is_err(), "{name} -> {target:?} was made");
    }
}

#[test]
fn a_name_with_dots_or_a_root_is_refused_by_name_and_the_folder_above_is_untouched() {
    for name in ["../evil", "a/../../evil", "a/../b", "/abs/file"] {
        let bytes = stream(|b| entry(b, name, EntryType::Regular, None, 0o644, b"x"));
        let to = scratch("name");
        let error = unpack(&bytes[..], &to, 0o022, Limits::default()).unwrap_err();
        assert!(error.starts_with(&format!("{name}: ")), "{name}: {error}");
        assert!(!to.parent().unwrap().join("evil").exists());
        assert!(!to.join("b").exists());
    }
    let long = "d/".repeat(MAX_NAME_BYTES);
    let mut header = Header::new_gnu();
    header.set_size(0);
    header.set_mode(0o644);
    header.set_cksum();
    let bytes = stream(|b| b.append_data(&mut header, &long, &b""[..]).unwrap());
    let keep1 = scratch("name-long");
    let error = unpack(&bytes[..], &keep1, 0o022, Limits::default()).unwrap_err();
    assert!(error.contains(&format!("the name is over {MAX_NAME_BYTES} bytes")), "{error}");
}

#[test]
fn a_device_a_pipe_and_a_sparse_entry_are_refused_by_their_kind() {
    for kind in [EntryType::Char, EntryType::Block, EntryType::Fifo, EntryType::GNUSparse] {
        let bytes = stream(|b| entry(b, "thing", kind, None, 0o644, b""));
        let to = scratch("kinds");
        let error = unpack(&bytes[..], &to, 0o022, Limits::default()).unwrap_err();
        assert!(error.starts_with("thing: an entry of the kind") && error.contains("is refused"), "{kind:?}: {error}");
        assert!(fs::symlink_metadata(to.join("thing")).is_err());
    }
    // a sparse member with an empty real size field: the tar reader stops at the header, the stream is refused as damaged and the error names the field
    let mut header = Header::new_gnu();
    header.as_gnu_mut().unwrap().name[..5].copy_from_slice(b"thing");
    header.set_entry_type(EntryType::GNUSparse);
    header.set_size(0);
    header.set_mode(0o644);
    header.set_cksum();
    let bytes = stream(|b| b.append(&header, &b""[..]).unwrap());
    let to = scratch("kinds-damaged");
    let error = unpack(&bytes[..], &to, 0o022, Limits::default()).unwrap_err();
    assert!(error.contains("cut or damaged") && error.contains("real_size"), "{error}");
    assert!(fs::symlink_metadata(to.join("thing")).is_err());
}

#[cfg(unix)]
#[test]
fn a_hard_link_to_a_file_outside_the_folder_is_refused() {
    let elsewhere = scratch("hard-elsewhere");
    fs::write(elsewhere.join("secret"), "the bytes of a file outside").unwrap();
    // the targets are relative texts: one reaches the file made beside the folder, one a file that is missing, one is a text of 186 bytes
    // (a long link record in the stream)
    let beside = format!("../{}/secret", elsewhere.file_name().unwrap().to_string_lossy());
    let deep = format!("{}secret", "../".repeat(60));
    assert!(deep.len() > 100);
    for target in [beside.as_str(), "../hard-elsewhere-missing/secret", deep.as_str()] {
        let bytes = stream(|b| entry(b, "h", EntryType::Link, Some(target), 0o644, b""));
        let to = scratch("hard");
        let error = unpack(&bytes[..], &to, 0o022, Limits::default()).unwrap_err();
        assert!(error.starts_with("h: "), "{target}: {error}");
        assert!(fs::symlink_metadata(to.join("h")).is_err(), "{target}");
    }
}

/// The link `a/b/c/l` stays inside. The same link in the top folder would lead three folders above it.
#[cfg(unix)]
#[test]
fn a_hard_link_is_made_of_a_file_of_the_stream_and_of_nothing_else() {
    let deep = |b: &mut Builder<Vec<u8>>| {
        entry(b, "home/x/.ssh/id", EntryType::Regular, None, 0o644, b"of the stream");
        entry(b, "a/b/c/l", EntryType::Symlink, Some("../../../home/x/.ssh/id"), 0o777, b"");
    };
    for target in ["a/b/c/l", "./a/b/c/l", "a/b", "before", "gone"] {
        let bytes = stream(|b| {
            deep(b);
            entry(b, "l2", EntryType::Link, Some(target), 0o777, b"");
        });
        let to = scratch("hard-of-link");
        fs::write(to.join("before"), "it was here").unwrap();
        let why = unpack(&bytes[..], &to, 0o022, Limits::default()).unwrap_err();
        assert!(why.starts_with("l2: a hard link is a second name of a file"), "{target}: {why}");
        assert!(fs::symlink_metadata(to.join("l2")).is_err(), "{target}");
    }
    let bytes = stream(|b| {
        deep(b);
        entry(b, "l2", EntryType::Link, Some("home/x/.ssh/id"), 0o777, b"");
    });
    let to = scratch("hard-of-file");
    unpack(&bytes[..], &to, 0o022, Limits::default()).unwrap();
    assert_eq!(fs::read_to_string(to.join("l2")).unwrap(), "of the stream");
    // the root of a box can have two names for one of its links
    let bytes = stream(|b| {
        entry(b, "etc/mawk", EntryType::Regular, None, 0o755, b"awk");
        entry(b, "etc/awk", EntryType::Symlink, Some("mawk"), 0o777, b"");
        entry(b, "usr/awk", EntryType::Link, Some("etc/awk"), 0o777, b"");
    });
    let to = scratch("hard-system");
    unpack_system(&bytes[..], &to).unwrap();
    assert_eq!(fs::read_link(to.join("usr/awk")).unwrap(), PathBuf::from("mawk"));
}

#[test]
fn the_counts_of_entries_and_bytes_are_capped_with_a_named_error() {
    let bytes = stream(|b| {
        for at in 0..5 {
            entry(b, &format!("f{at}"), EntryType::Regular, None, 0o644, b"0123456789");
        }
    });
    let keep2 = scratch("cap-entries");
    let error = unpack(&bytes[..], &keep2, 0o022, Limits { entries: 4, bytes: 1 << 20 }).unwrap_err();
    assert_eq!(error, "the stream carries more entries than its cap of 4");
    let keep3 = scratch("cap-bytes");
    let error = unpack(&bytes[..], &keep3, 0o022, Limits { entries: 100, bytes: 35 }).unwrap_err();
    assert_eq!(error, "the stream carries more bytes of files than its cap of 35");
    let keep4 = scratch("cap-ok");
    let done = unpack(&bytes[..], &keep4, 0o022, Limits { entries: 5, bytes: 50 }).unwrap();
    assert_eq!(done, Unpacked { entries: 5, bytes: 50, of_git: 0 });
}

#[cfg(unix)]
#[test]
fn a_path_below_a_link_of_the_folder_is_refused_and_the_folder_behind_the_link_stays_empty() {
    let elsewhere = scratch("below-elsewhere");
    let to = scratch("below");
    std::os::unix::fs::symlink(&elsewhere, to.join("door")).unwrap();
    for (name, kind) in [("door/file", EntryType::Regular), ("door/sub/", EntryType::Directory), ("door/sub/file", EntryType::Regular)] {
        let bytes = stream(|b| entry(b, name, kind, None, 0o644, b"x"));
        let error = unpack(&bytes[..], &to, 0o022, Limits::default()).unwrap_err();
        assert!(error.contains("goes through a link"), "{name}: {error}");
    }
    assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0, "the folder behind the link stays empty");
}

#[test]
fn a_file_entry_with_the_name_of_a_folder_is_refused() {
    let bytes = stream(|b| entry(b, "dir/", EntryType::Regular, None, 0o000, b""));
    let to = scratch("slash");
    let error = unpack(&bytes[..], &to, 0o022, Limits::default()).unwrap_err();
    assert_eq!(error, "dir: a Regular entry has the name of a folder");
    assert!(!to.join("dir").exists());
}

#[cfg(unix)]
#[test]
fn a_file_of_the_stream_takes_the_place_of_a_link_and_the_file_behind_the_link_stays() {
    let elsewhere = scratch("replace-elsewhere");
    fs::write(elsewhere.join("keep"), "as it was").unwrap();
    let to = scratch("replace");
    std::os::unix::fs::symlink(elsewhere.join("keep"), to.join("f")).unwrap();
    let bytes = stream(|b| entry(b, "f", EntryType::Regular, None, 0o644, b"from the stream"));
    unpack(&bytes[..], &to, 0o022, Limits::default()).unwrap();
    assert_eq!(fs::read_to_string(elsewhere.join("keep")).unwrap(), "as it was");
    assert!(fs::symlink_metadata(to.join("f")).unwrap().is_file());
    assert_eq!(fs::read_to_string(to.join("f")).unwrap(), "from the stream");
}

#[cfg(unix)]
#[test]
fn a_folder_with_the_mode_zero_stays_open_to_its_owner_and_takes_its_files() {
    let bytes = stream(|b| {
        entry(b, "closed/", EntryType::Directory, None, 0o000, b"");
        entry(b, "closed/file", EntryType::Regular, None, 0o644, b"in a closed folder");
    });
    let to = scratch("closed");
    unpack(&bytes[..], &to, 0o022, Limits::default()).unwrap();
    assert_eq!(mode_of(&to.join("closed")) & 0o700, 0o700);
    assert_eq!(fs::read_to_string(to.join("closed/file")).unwrap(), "in a closed folder");
}

#[test]
fn a_stream_that_ends_inside_a_file_is_an_error_and_a_file_before_it_stays() {
    let bytes = stream(|b| {
        entry(b, "first", EntryType::Regular, None, 0o644, b"whole");
        entry(b, "second", EntryType::Regular, None, 0o644, &[7u8; 4000]);
    });
    let cut = &bytes[..1024 + 512 + 100];
    let to = scratch("cut");
    let error = unpack(cut, &to, 0o022, Limits::default()).unwrap_err();
    assert!(error.contains("second") || error.contains("cut or damaged"), "{error}");
    assert_eq!(fs::read_to_string(to.join("first")).unwrap(), "whole");
}

#[test]
fn the_text_of_a_link_is_judged_against_the_folder_of_the_link() {
    for (path, target) in [("l", ".."), ("l", "../x"), ("a/l", "../../x"), ("l", "a/.."), ("l", "a/../.."), ("a/l", "b/../../..")] {
        assert!(!link_stays_inside(path, target), "{path} -> {target}");
    }
    for (path, target) in [("l", "a"), ("l", "./a"), ("a/l", "../a"), ("a/b/l", "../../x/y"), ("a/b/l", ".."), ("l", "a/b/c"), ("a/l", "b//c")] {
        assert!(link_stays_inside(path, target), "{path} -> {target}");
    }
}

#[test]
fn the_git_folder_in_the_results_of_a_job_stays_out_and_is_counted() {
    let bytes = stream(|b| {
        entry(b, ".git/", EntryType::Directory, None, 0o755, b"");
        entry(b, ".git/config", EntryType::Regular, None, 0o644, b"of the job");
        entry(b, "sub/.GIT/config", EntryType::Regular, None, 0o644, b"of the job");
        entry(b, "sub/new.txt", EntryType::Regular, None, 0o644, b"of the job");
    });
    let to = scratch("results-git");
    fs::create_dir_all(to.join(".git")).unwrap();
    fs::write(to.join(".git/config"), "of the person").unwrap();
    let done = unpack_results(bytes.as_slice(), &to, 0o077).unwrap();
    assert_eq!(done.of_git, 2);
    assert_eq!(fs::read_to_string(to.join(".git/config")).unwrap(), "of the person");
    assert_eq!(fs::read_to_string(to.join("sub/new.txt")).unwrap(), "of the job");
    assert!(!to.join("sub/.GIT").exists());
    // the files of a job on their way to a machine come as they are
    unpack(bytes.as_slice(), &to, 0o077, Limits::default()).unwrap();
    assert_eq!(fs::read_to_string(to.join(".git/config")).unwrap(), "of the job");
}

#[test]
fn a_stream_that_breaks_off_between_two_files_is_an_error() {
    let bytes = stream(|b| {
        entry(b, "first", EntryType::Regular, None, 0o644, b"whole");
        entry(b, "second", EntryType::Regular, None, 0o644, &[7u8; 1024]);
    });
    // a block for the header and the blocks of the bytes, for each of the two
    for end in [0, 1024, 1024 + 512 + 1024] {
        let to = scratch("breaks-off");
        let error = unpack(&bytes[..end], &to, 0o022, Limits::default()).unwrap_err();
        assert!(error.contains("breaks off"), "{end}: {error}");
        // one block of zeros ends a stream
        unpack(&bytes[..end].iter().copied().chain([0; 512]).collect::<Vec<u8>>()[..], &to, 0o022, Limits::default()).unwrap();
    }
}

/// A Mac takes the two names of each pair for one, another system may not.
const TWO_NAMES: [(&str, &str); 3] = [("AB", "Ab"), ("st", "\u{17f}t"), ("e\u{301}", "\u{e9}")];

/// The text of the file at a name that the disk holds with these very letters.
fn text_at(folder: &Path, name: &str) -> Option<String> {
    let (above, last) = name.rsplit_once('/').map_or((folder.to_path_buf(), name), |(above, last)| (folder.join(above), last));
    let holds = fs::read_dir(&above).ok()?.any(|entry| entry.unwrap().file_name().to_str() == Some(last));
    holds.then(|| fs::read_to_string(above.join(last)).unwrap())
}

#[test]
fn two_files_of_a_stream_that_are_one_on_this_disk_are_refused_with_both_names() {
    for (first, second) in TWO_NAMES {
        let bytes = stream(|b| {
            entry(b, first, EntryType::Regular, None, 0o644, b"first");
            entry(b, second, EntryType::Regular, None, 0o644, b"second");
        });
        let to = scratch("two-names");
        match unpack(&bytes[..], &to, 0o022, Limits::default()) {
            Ok(_) => assert_eq!((text_at(&to, first).as_deref(), text_at(&to, second).as_deref()), (Some("first"), Some("second"))),
            Err(why) => {
                assert!(why.contains(&format!("{first:?} and {second:?}")), "{why}");
                assert_eq!(text_at(&to, first).as_deref(), Some("first"));
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn a_link_of_a_stream_and_a_file_below_its_other_name_are_refused_with_both_names() {
    for (first, second) in TWO_NAMES {
        let below = format!("{second}/x");
        let bytes = stream(|b| {
            entry(b, "real/x", EntryType::Regular, None, 0o644, b"as it was");
            entry(b, first, EntryType::Symlink, Some("real"), 0o777, b"");
            entry(b, &below, EntryType::Regular, None, 0o644, b"below the other name");
        });
        let to = scratch("two-names-link");
        if let Err(why) = unpack(&bytes[..], &to, 0o022, Limits::default()) {
            assert!(why.contains(&format!("{first:?} and {below:?}")), "{why}");
        }
        assert_eq!(fs::read_to_string(to.join("real/x")).unwrap(), "as it was");
    }
}

#[test]
fn an_entry_that_comes_twice_and_a_second_name_of_a_file_come_through() {
    let bytes = stream(|b| {
        entry(b, "a", EntryType::Regular, None, 0o644, b"first");
        entry(b, "b", EntryType::Link, Some("a"), 0o644, b"");
        entry(b, "b", EntryType::Regular, None, 0o644, b"second");
        entry(b, "c", EntryType::Regular, None, 0o644, b"third");
        entry(b, "a", EntryType::Regular, None, 0o644, b"fourth");
    });
    let to = scratch("twice");
    unpack(&bytes[..], &to, 0o022, Limits::default()).unwrap();
    for (name, text) in [("a", "fourth"), ("b", "second"), ("c", "third")] {
        assert_eq!(fs::read_to_string(to.join(name)).unwrap(), text, "{name}");
    }
}

#[cfg(not(unix))]
#[test]
fn a_link_of_a_stream_is_not_made_on_a_system_where_a_job_has_no_links() {
    let bytes = stream(|b| {
        for (name, target) in [("up", "..\\..\\x"), ("drive", "C:\\Windows"), ("beside", "file")] {
            entry(b, name, EntryType::Symlink, Some(target), 0o777, b"");
        }
        entry(b, "file", EntryType::Regular, None, 0o644, b"a file");
    });
    let to = scratch("no-links");
    unpack(&bytes[..], &to, 0o022, Limits::default()).unwrap();
    assert_eq!(fs::read_dir(&to).unwrap().map(|entry| entry.unwrap().file_name()).collect::<Vec<_>>(), ["file"]);
}

fn packed(root: &Path, names: &[&str], odd: Odd) -> (Vec<u8>, Result<(), NotPacked>) {
    let mut bytes = Vec::new();
    let done = pack(root, &names.iter().map(|name| name.to_string()).collect::<Vec<_>>(), odd, &mut bytes);
    (bytes, done)
}

#[cfg(unix)]
#[test]
fn what_is_packed_comes_out_as_it_was() {
    use std::os::unix::fs::PermissionsExt;
    let (from, to) = (scratch("pack-from"), scratch("pack-to"));
    let long = format!("{}/file", vec!["a_folder_with_a_long_name"; 12].join("/"));
    fs::create_dir_all(from.join(&long).parent().unwrap()).unwrap();
    let big: Vec<u8> = (0..200_000u32).map(|n| (n % 251) as u8).collect();
    let files: [(&str, &[u8]); 4] = [(&long, &big), ("empty", b""), ("run.sh", b"#!/bin/sh\n"), ("\u{e9}", b"accent")];
    for (name, bytes) in files {
        fs::write(from.join(name), bytes).unwrap();
    }
    fs::set_permissions(from.join("run.sh"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::create_dir(from.join("folder")).unwrap();
    std::os::unix::fs::symlink("run.sh", from.join("link")).unwrap();
    let then = UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    fs::File::options().write(true).open(from.join("empty")).unwrap().set_modified(then).unwrap();
    let names = [long.as_str(), "empty", "run.sh", "\u{e9}", "folder", "link"];
    let (bytes, done) = packed(&from, &names, Odd::Refused);
    done.unwrap();
    assert_eq!(unpack(&bytes[..], &to, 0o022, Limits::default()).unwrap().entries, names.len());
    assert_eq!(fs::read(to.join(&long)).unwrap(), big);
    assert_eq!(fs::read(to.join("\u{e9}")).unwrap(), b"accent");
    assert_eq!(fs::metadata(to.join("empty")).unwrap().modified().unwrap(), then);
    assert_eq!(mode_of(&to.join("run.sh")), 0o755);
    assert!(to.join("folder").is_dir());
    assert_eq!(fs::read_link(to.join("link")).unwrap(), PathBuf::from("run.sh"));
    // nothing at all is a whole stream as well
    let (bytes, done) = packed(&from, &[], Odd::Refused);
    done.unwrap();
    assert_eq!(unpack(&bytes[..], &to, 0o022, Limits::default()).unwrap().entries, 0);
}

#[cfg(unix)]
#[test]
fn a_file_behind_a_link_is_not_packed_and_the_stream_that_began_is_refused() {
    let home = scratch("pack-home");
    fs::write(home.join("key"), "of the person").unwrap();
    let from = scratch("pack-link");
    fs::write(from.join("first"), "first").unwrap();
    std::os::unix::fs::symlink(&*home, from.join("keys")).unwrap();
    for name in ["keys/key", "missing"] {
        let (bytes, done) = packed(&from, &["first", name], Odd::LeftOut);
        assert!(matches!(&done, Err(NotPacked::File(why)) if why.starts_with(name)), "{done:?}");
        assert!(!bytes.windows(13).any(|part| part == b"of the person"));
        let error = unpack(&bytes[..], &scratch("pack-refused"), 0o022, Limits::default()).unwrap_err();
        assert!(error.contains("cut or damaged"), "{name}: {error}");
    }
}

#[cfg(unix)]
#[test]
fn a_pipe_is_refused_or_left_out() {
    let from = scratch("pack-pipe");
    fs::write(from.join("last"), "last").unwrap();
    let pipe = std::ffi::CString::new(from.join("pipe").to_str().unwrap()).unwrap();
    // SAFETY: a C string that lives through the call.
    assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
    assert!(matches!(packed(&from, &["pipe", "last"], Odd::Refused).1, Err(NotPacked::File(why)) if why.contains("is no file")));
    let (bytes, done) = packed(&from, &["pipe", "last"], Odd::LeftOut);
    done.unwrap();
    assert_eq!(unpack(&bytes[..], &scratch("pack-pipe-to"), 0o022, Limits::default()).unwrap().entries, 1);
}

#[test]
fn a_file_that_became_shorter_fills_its_place_and_is_told() {
    let mut whole = Whole { from: &b"abc"[..], left: 600, wrong: None };
    let mut bytes = Vec::new();
    whole.read_to_end(&mut bytes).unwrap();
    assert_eq!((bytes.len(), &bytes[..4]), (600, &b"abc\0"[..]));
    assert!(whole.wrong.unwrap().contains("shorter"));
}

#[test]
fn a_stream_that_nobody_takes_is_told_as_such() {
    struct Gone;
    impl Write for Gone {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let from = scratch("pack-gone");
    fs::write(from.join("a"), "a").unwrap();
    assert!(matches!(pack(&from, &["a".to_string()], Odd::Refused, Gone), Err(NotPacked::Stream(_))));
}
