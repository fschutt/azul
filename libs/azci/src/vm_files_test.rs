use super::*;
use std::os::unix::fs::{symlink, PermissionsExt};

struct Two {
    here: Vec<Place>,
    there: Vec<Place>,
}

const MOST: Most = Most { bytes: 1 << 20, files: 1000 };

fn two(name: &str, rules: &[(&str, Way)]) -> Two {
    let top = std::env::temp_dir().join(format!("azci-vm-files-{}-{name}", std::process::id()));
    let place = |side: &str| {
        let folder = top.join(side);
        fs::create_dir_all(&folder).unwrap();
        vec![Place { folder: fs::canonicalize(folder).unwrap(), rules: rules.iter().map(|(path, way)| (PathBuf::from(path), *way)).collect() }]
    };
    Two { here: place("here"), there: place("there") }
}

fn carried(from: &[Place], to: &[Place], before: &List, which: Send, side: Side) -> Result<List, Broken> {
    let now = look(from).unwrap();
    let mut stream = Vec::new();
    send(&mut stream, from, before, &now, which).unwrap();
    receive(&mut stream.as_slice(), to, side, MOST)?;
    Ok(now)
}

/// A stream with one thing in it, as only a hostile sender makes it.
fn one(kind: u8, path: &[u8], rest: &[u8]) -> Vec<u8> {
    let mut out = vec![kind, 0, 0, 0, 0];
    out.extend((path.len() as u16).to_le_bytes());
    out.extend(path);
    out.extend(rest);
    out.push(END);
    out
}

fn file(size: u64, bytes: &[u8]) -> Vec<u8> {
    let mut out = 0o4755u32.to_le_bytes().to_vec();
    out.extend(1_700_000_000i64.to_le_bytes());
    out.extend(5u32.to_le_bytes());
    out.extend(size.to_le_bytes());
    out.extend(bytes);
    out
}

#[test]
fn changes_go_over_and_nothing_else() {
    let Two { here, there } = two("changes", &[("", Way::Both)]);
    let at = |place: &[Place], name: &str| place[0].folder.join(name);
    fs::create_dir_all(at(&here, "a/b")).unwrap();
    fs::write(at(&here, "a/b/one"), "one").unwrap();
    fs::set_permissions(at(&here, "a/b/one"), fs::Permissions::from_mode(0o755)).unwrap();
    symlink("one", at(&here, "a/b/link")).unwrap();
    let list = carried(&here, &there, &List::new(), Send::All, Side::Host).unwrap();
    let meta = fs::metadata(at(&there, "a/b/one")).unwrap();
    assert_eq!((fs::read(at(&there, "a/b/one")).unwrap().as_slice(), meta.mode() & 0o777), (b"one".as_slice(), 0o755));
    assert_eq!((meta.mtime(), meta.mtime_nsec()), { let own = fs::metadata(at(&here, "a/b/one")).unwrap(); (own.mtime(), own.mtime_nsec()) });
    assert_eq!(fs::read_link(at(&there, "a/b/link")).unwrap(), Path::new("one"));
    assert_eq!(differs(&list, &look(&here).unwrap()), (0, 0));
    // a file in the place of a folder, and one that is gone
    fs::remove_dir_all(at(&here, "a/b")).unwrap();
    fs::write(at(&here, "a/b"), "now a file").unwrap();
    carried(&here, &there, &list, Send::All, Side::Host).unwrap();
    assert_eq!(fs::read(at(&there, "a/b")).unwrap(), b"now a file");
}

#[test]
fn what_the_job_only_reads_does_not_come_out() {
    let Two { here, there } = two("ways", &[("", Way::Both), (".git", Way::In), ("sub/module", Way::Both)]);
    for folder in [".git", "sub/module"] {
        fs::create_dir_all(here[0].folder.join(folder)).unwrap();
        fs::create_dir_all(there[0].folder.join(folder)).unwrap();
    }
    for name in [".git/config", "sub/module/file", "file"] {
        fs::write(here[0].folder.join(name), "x").unwrap();
    }
    carried(&here, &there, &List::new(), Send::Written, Side::Host).unwrap();
    assert!(there[0].folder.join("file").is_file() && there[0].folder.join("sub/module/file").is_file());
    assert!(!there[0].folder.join(".git/config").exists());
}

#[test]
fn a_machine_that_lies_is_refused() {
    let Two { there, .. } = two("lies", &[("", Way::Both), (".git", Way::In), ("sub/module", Way::Both)]);
    let top = &there[0].folder;
    let outside = top.parent().unwrap().join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::create_dir_all(top.join(".git")).unwrap();
    fs::create_dir_all(top.join("sub/module")).unwrap();
    fs::write(outside.join("key"), "secret").unwrap();
    symlink(&outside, top.join("door")).unwrap();
    symlink(outside.join("key"), top.join("name")).unwrap();
    let take = |stream: Vec<u8>| receive(&mut stream.as_slice(), &there, Side::Host, MOST);
    for path in ["../outside/key", "/etc/passwd", "a/../../outside/key", ".", "", "a//b", ".git/config", ".git", "sub", "sub/module"] {
        assert!(matches!(take(one(FILE, path.as_bytes(), &file(1, b"x"))), Err(Broken::NotAllowed { .. })), "{path}");
        assert!(matches!(take(one(GONE, path.as_bytes(), &[])), Err(Broken::NotAllowed { .. })), "{path}");
    }
    // over a link to a folder
    assert!(take(one(FILE, b"door/new", &file(1, b"x"))).is_err());
    assert!(!outside.join("new").exists());
    // in the place of a link: the link goes, and what it names stays
    take(one(FILE, b"name", &file(1, b"x"))).unwrap();
    assert_eq!((fs::read(outside.join("key")).unwrap(), fs::read(top.join("name")).unwrap()), (b"secret".to_vec(), b"x".to_vec()));
    assert_eq!(fs::metadata(top.join("name")).unwrap().mode() & 0o7777, 0o755, "no set-id bit comes out");
    // more than it may be, a number that is none, and a stream that ends early
    assert!(matches!(take(one(FILE, b"big", &file(1 << 40, b""))), Err(Broken::TooMuch)));
    assert!(matches!(take(one(9, b"what", &[])), Err(Broken::NotKnown(_))));
    assert!(matches!(take(one(FILE, b"cut", &file(100, b"x"))), Err(Broken::Io(_))));
    let mut other = one(GONE, b"x", &[]);
    other[1] = 7;
    assert!(matches!(take(other), Err(Broken::NotKnown(_))));
    // the folder that a link names stays when the link is taken away
    take(one(GONE, b"door", &[])).unwrap();
    assert!(outside.join("key").is_file());
}
