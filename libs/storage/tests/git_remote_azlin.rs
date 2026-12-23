//! `git clone azlin::folder://...` with the real git and the real helper (feature
//! `encryption`; it needs a git that holds the `sha256` object format, 2.29).

#![cfg(feature = "encryption")]

#[path = "../../../scripts/ci/leave_out.rs"]
mod leave_out;

use leave_out::{leave_out, Needs};
use std::{env, path::PathBuf, process::Command};

use azul_storage::{
    crypto::DriveKey,
    meta::{merge::keep_both, Change, FolderBucket, MetaRepo},
};

fn git_supports_sha256() -> bool {
    let Ok(out) = Command::new("git").arg("--version").output() else {
        return false;
    };
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let version = text.split_whitespace().nth(2).unwrap_or("");
    let mut parts = version.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
    let (major, minor) = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
    major > 2 || (major == 2 && minor >= 29)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn git_clones_a_drive_index_with_the_same_commits() {
    if !git_supports_sha256() {
        leave_out(Needs::GitSha256, "git is missing or older than 2.29");
        return;
    }
    let root = env::temp_dir().join(format!("azul-git-remote-azlin-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let bucket = root.join("bucket");
    std::fs::create_dir_all(&bucket).unwrap();
    let key = [7u8; 32];
    let key_file = root.join("drive.key");
    std::fs::write(&key_file, hex(&key)).unwrap();

    let mut repo = MetaRepo::create(
        FolderBucket::new(&bucket),
        DriveKey::from_bytes(key),
        "laptop",
        "Laptop",
    )
    .unwrap();
    let pointer = b"azlin-pointer 1\nsize 4\n";
    let blob = repo.write_blob(pointer);
    repo.commit(
        &[Change::Put {
            path: "docs/a.txt".to_string(),
            id: blob,
        }],
        "first\n",
        &mut keep_both,
    )
    .unwrap();
    let blob = repo.write_blob(b"azlin-pointer 1\nsize 9\n");
    repo.commit(
        &[Change::Put {
            path: "b.txt".to_string(),
            id: blob,
        }],
        "second\n",
        &mut keep_both,
    )
    .unwrap();
    let head = repo.head().unwrap().to_hex();

    let helper = PathBuf::from(env!("CARGO_BIN_EXE_git-remote-azlin"));
    let mut paths = vec![helper.parent().unwrap().to_path_buf()];
    paths.extend(env::split_paths(&env::var_os("PATH").unwrap_or_default()));
    let path = env::join_paths(paths).unwrap();
    let clone = root.join("clone");
    let status = Command::new("git")
        .arg("clone")
        .arg(format!("azlin::folder://{}", bucket.display()))
        .arg(&clone)
        .env("PATH", &path)
        .env("AZLIN_DRIVE_KEY_FILE", &key_file)
        .env("GIT_TERMINAL_PROMPT", "0")
        .status()
        .unwrap();
    assert!(status.success(), "git clone: {status}");

    let log = Command::new("git")
        .arg("-C")
        .arg(&clone)
        .args(["log", "--format=%H"])
        .output()
        .unwrap();
    let commits: Vec<String> = String::from_utf8_lossy(&log.stdout)
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(commits.len(), 2);
    assert_eq!(commits[0], head, "the same commit ids");
    let file = Command::new("git")
        .arg("-C")
        .arg(&clone)
        .args(["show", "HEAD:docs/a.txt"])
        .output()
        .unwrap();
    assert_eq!(file.stdout, pointer);
    let _ = std::fs::remove_dir_all(&root);
}

/// An Azlin drive (`azlin::drive://<drive id>`) lives in an S3 bucket that the azdrive
/// command line reaches with the account's credentials and its HTTPS transport. The helper
/// hands such a URL to `azdrive cloud git-remote`, with git's input and output, and says so when
/// there is no azdrive to hand it to.
#[cfg(unix)]
#[test]
fn an_azlin_drive_url_is_handed_to_azdrive_cloud_with_gits_input_and_output() {
    use std::{
        io::Write,
        os::unix::fs::PermissionsExt,
        process::Stdio,
    };

    let root = env::temp_dir().join(format!("azul-git-remote-azdrive-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    // A stand-in azdrive: its arguments, then what git wrote (shell builtins only).
    let script = root.join("azdrive");
    std::fs::write(
        &script,
        "#!/bin/sh\necho \"$@\"\nwhile IFS= read -r line; do printf '%s\\n' \"$line\"; done\n",
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let helper = PathBuf::from(env!("CARGO_BIN_EXE_git-remote-azlin"));

    let mut child = Command::new(&helper)
        .args(["origin", "drive://d_1"])
        .env("PATH", &root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"capabilities\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "cloud --drive d_1 git-remote origin drive://d_1\ncapabilities\n"
    );

    std::fs::remove_file(&script).unwrap();
    let out = Command::new(&helper)
        .args(["origin", "drive://d_1"])
        .env("PATH", &root)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!out.status.success());
    let text = String::from_utf8_lossy(&out.stderr);
    assert!(text.contains("azdrive cloud git-remote"), "{text}");
    let _ = std::fs::remove_dir_all(&root);
}

/// `git remote add drive azlin::drive://d_1`, then `git fetch drive`, in a repository that is there
/// already: the first fetch brings the history, the next one what is new, and a push is refused. The
/// stand-in `azdrive` serves the drive from a folder, as the real one serves it from the account's
/// bucket.
#[cfg(unix)]
#[test]
fn a_drive_is_added_as_a_remote_and_fetched_into_a_repository_that_is_there() {
    use std::os::unix::fs::PermissionsExt;

    if !git_supports_sha256() {
        leave_out(Needs::GitSha256, "git is missing or older than 2.29");
        return;
    }
    let root = env::temp_dir().join(format!("azul-git-remote-add-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let bucket = root.join("bucket");
    let bin = root.join("bin");
    std::fs::create_dir_all(&bucket).unwrap();
    std::fs::create_dir_all(&bin).unwrap();
    let key = [9u8; 32];
    let key_file = root.join("drive.key");
    std::fs::write(&key_file, hex(&key)).unwrap();
    let mut repo = MetaRepo::create(
        FolderBucket::new(&bucket),
        DriveKey::from_bytes(key),
        "laptop",
        "Laptop",
    )
    .unwrap();
    let mut put = |path: &str, size: usize| {
        let id = repo.write_blob(format!("azlin-pointer 1\nsize {size}\n").as_bytes());
        let change = Change::Put { path: path.to_string(), id };
        repo.commit(&[change], "a change\n", &mut keep_both).unwrap();
        repo.head().unwrap().to_hex()
    };
    let first = put("docs/a.txt", 4);

    // azdrive cloud --drive d_1 git-remote <remote> <url>
    let helper = PathBuf::from(env!("CARGO_BIN_EXE_git-remote-azlin"));
    let script = bin.join("azdrive");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\n[ \"$1 $2 $3 $4\" = 'cloud --drive d_1 git-remote' ] || exit 9\nexec '{}' \"$5\" 'folder://{}'\n",
            helper.display(),
            bucket.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut paths = vec![bin, helper.parent().unwrap().to_path_buf()];
    paths.extend(env::split_paths(&env::var_os("PATH").unwrap_or_default()));
    let path = env::join_paths(paths).unwrap();
    let git = |folder: &str, args: &[&str]| {
        let out = Command::new("git")
            .arg("-C")
            .arg(root.join(folder))
            .args(args)
            .env("PATH", &path)
            .env("AZLIN_DRIVE_KEY_FILE", &key_file)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
        (out.status.success(), text, String::from_utf8_lossy(&out.stderr).to_string())
    };
    let ok = |folder: &str, args: &[&str]| {
        let (ok, out, err) = git(folder, args);
        assert!(ok, "git {args:?}: {err}");
        out
    };

    let mine = root.join("mine");
    std::fs::create_dir_all(&mine).unwrap();
    ok("mine", &["init", "-q", "--object-format=sha256"]);
    std::fs::write(mine.join("own.txt"), "own").unwrap();
    ok("mine", &["add", "own.txt"]);
    ok("mine", &["-c", "user.name=t", "-c", "user.email=t@localhost", "commit", "-qm", "own"]);
    let own = ok("mine", &["rev-parse", "HEAD"]);

    ok("mine", &["remote", "add", "drive", "azlin::drive://d_1"]);
    ok("mine", &["fetch", "-q", "drive"]);
    assert_eq!(ok("mine", &["rev-parse", "drive/main"]), first);
    let second = put("b.txt", 9);
    ok("mine", &["fetch", "-q", "drive"]);
    assert_eq!(ok("mine", &["log", "--format=%H", "drive/main"]), format!("{second}\n{first}"));
    assert_eq!(ok("mine", &["show", "drive/main:docs/a.txt"]), "azlin-pointer 1\nsize 4");
    assert_eq!(ok("mine", &["rev-parse", "HEAD"]), own, "the repository's own branch stays");
    ok("mine", &["fsck", "--strict"]);

    // The remote is read-only.
    let (pushed, ..) = git("mine", &["push", "-q", "drive", "HEAD:refs/heads/main"]);
    assert!(!pushed);
    ok("mine", &["fetch", "-q", "drive"]);
    assert_eq!(ok("mine", &["rev-parse", "drive/main"]), second);

    // A repository of the older object format cannot hold these commits: git says so, and nothing
    // of it changes.
    std::fs::create_dir_all(root.join("sha1")).unwrap();
    ok("sha1", &["init", "-q", "--object-format=sha1"]);
    ok("sha1", &["remote", "add", "drive", "azlin::drive://d_1"]);
    let (fetched, _, why) = git("sha1", &["fetch", "-q", "drive"]);
    assert!(!fetched, "{why}");
    assert_eq!(ok("sha1", &["for-each-ref"]), "");
    let _ = std::fs::remove_dir_all(&root);
}
