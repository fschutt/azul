//! Tests of the creators of folders and files: what a creator makes when the umask of the user is
//! 002, as it is for a user of Ubuntu or Linux Mint. Plain `std` only, so that a crate that lacks
//! the dependency on azlin-storage compiles this file by path.

// Each crate that compiles this file by path takes the helpers that its tests call.
#![allow(dead_code)]

use std::path::{Path, PathBuf};

/// The permission bits (`rwxrwxrwx`) of `path`, a link followed: what a test of a creator compares
/// with `0o600` for a file and `0o700` for a folder.
///
/// # Panics
///
/// When `path` is unreadable.
#[must_use]
pub fn mode_bits(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .expect("the path to measure is there")
        .permissions()
        .mode()
        & 0o777
}

/// Asserts that `root` and every folder, file and link below it is private: `0o700` for a folder,
/// `0o600` for a file. The failure text lists every entry with its bits, so a side file that took
/// the umask shows by its name.
///
/// # Panics
///
/// When an entry has other bits.
pub fn assert_private_tree(root: &Path) {
    let lines = listing(root, root);
    let list = lines.join("\n  ");
    assert_eq!(
        mode_bits(root),
        0o700,
        "the folder {} is private; the entries below it:\n  {list}",
        root.display()
    );
    for line in &lines {
        let private = line.starts_with("d0700 ") || line.starts_with("-0600 ");
        assert!(
            private,
            "every entry below {} is private (folders 0700, files 0600), this one is {line}; all entries:\n  {list}",
            root.display()
        );
    }
    assert!(
        !lines.is_empty(),
        "the folder {} holds entries that the creator made",
        root.display()
    );
}

/// The names of the entries directly in `dir`, in the order of the names: what a test compares with
/// the list of the files that the creator and the engine make.
///
/// # Panics
///
/// When `dir` is unreadable.
#[must_use]
pub fn entry_names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .expect("the folder to list is there")
        .map(|e| e.expect("an entry").file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// A folder below the target folder of the workspace, removed when dropped.
pub(crate) struct Top(pub(crate) PathBuf);

impl Top {
    /// A new folder in `parent` that no other test holds, named by the process and the clock.
    fn made_in(parent: &Path) -> Top {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        Top::made_with(parent, nanos)
    }

    /// A new folder in `parent` named by the process, `stamp` and a count. The folder is made with `create_dir`, which fails for a name
    /// that exists, so tests of one process that start in the same tick of the clock get two folders (with one folder, the children of
    /// two tests wrote into the same place and the second found the mark of the first).
    pub(crate) fn made_with(parent: &Path, stamp: u128) -> Top {
        for count in 0_u32.. {
            let path = parent.join(format!("azul-umask-002-{}-{stamp:x}-{count}", std::process::id()));
            match std::fs::create_dir(&path) {
                Ok(()) => return Top(path),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => panic!("the folder of the test {}: {e}", path.display()),
            }
        }
        unreachable!("more than u32::MAX folders of one name exist")
    }
}

impl Drop for Top {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Runs `body` with the umask 002 of a user of Ubuntu or Linux Mint: the test starts itself again in
/// a child process (so the umask of the other tests stays as it is), the child makes a folder of its
/// own below the temporary folder, 140 characters of names deep, and calls `body` with it. A test
/// of a creator writes its folders and files there and compares their bits with `0o700` and
/// `0o600`; the folder the child made for `body` itself is a plain one and shows the umask (the
/// group can write in it), which the child checks first, so a body that sees `0o700` for a folder
/// the creator made owes it to the creator.
///
/// `module` is the caller's `module_path!()` and `name` the name of the test function: the child
/// runs exactly that test, and leaves its mark when `body` returned; the call fails when the mark
/// is missing.
///
/// # Panics
///
/// When the child fails to start, `body` fails in it, or the name matches another test.
pub fn under_umask_002(module: &str, name: &str, body: impl FnOnce(&Path)) {
    const BASE: &str = "AZLIN_UMASK_002_BASE";
    if let Some(top) = std::env::var_os(BASE) {
        let top = PathBuf::from(top);
        let deep = top
            .join("a".repeat(60))
            .join("b".repeat(60))
            .join("c".repeat(20));
        std::fs::create_dir_all(&deep).expect("the deep folder of the child");
        assert_ne!(
            mode_bits(&deep) & 0o020,
            0,
            "the child runs with umask 002, so a plain folder is open to the group"
        );
        body(&deep);
        for line in listing(&deep, &deep) {
            println!("{SHOW_PREFIX}{line}");
        }
        std::fs::create_dir(top.join("ran")).expect("the mark of the child");
        return;
    }
    // The folder of the test is below the target folder of the workspace (the crates that compile this file by path sit in `libs/<name>`),
    // as the folders of the other tests are: the system's temp folder is read in `scratch.rs` only.
    let parent = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    std::fs::create_dir_all(&parent).expect("the target folder of the workspace");
    let top = Top::made_in(&parent);
    let crate_relative = module.split_once("::").map_or(module, |(_, rest)| rest);
    let test = format!("{crate_relative}::{name}");
    let exe = std::env::current_exe().expect("the test binary");
    let out = std::process::Command::new("sh")
        .arg("-c")
        .arg("umask 002 && exec \"$0\" \"$@\"")
        .arg(&exe)
        .args([test.as_str(), "--exact", "--nocapture", "--test-threads=1"])
        .env(BASE, &top.0)
        .output()
        .expect("the child starts");
    assert!(
        out.status.success(),
        "{test} under umask 002:\n{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        top.0.join("ran").exists(),
        "the child found another test than {test}"
    );
    if std::env::var_os("AZLIN_UMASK_SHOW").is_some() {
        let text = String::from_utf8_lossy(&out.stdout);
        println!("{test} under umask 002, mode and name of what the creator made:");
        for line in text.lines().filter_map(|l| l.strip_prefix(SHOW_PREFIX)) {
            println!("  {line}");
        }
    }
}

/// The lead of a line of the child that lists what its body made.
const SHOW_PREFIX: &str = "umask-002-made: ";

/// The mode and the name (below `root`) of every folder, file and link below `dir`, one line each,
/// in the order of the names.
fn listing(root: &Path, dir: &Path) -> Vec<String> {
    let mut names: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|entries| entries.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    names.sort();
    let mut lines = Vec::new();
    for path in names {
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        let name = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .display()
            .to_string();
        let kind = if meta.is_dir() {
            'd'
        } else if meta.is_file() {
            '-'
        } else {
            'l'
        };
        let bits = {
            use std::os::unix::fs::PermissionsExt;
            meta.permissions().mode() & 0o777
        };
        lines.push(format!("{kind}{bits:04o} {name}"));
        if meta.is_dir() {
            lines.extend(listing(root, &path));
        }
    }
    lines
}
