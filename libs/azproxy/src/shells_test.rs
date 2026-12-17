//! The scripts of the owner's commands, run by a real shell on a tree of a test, as the user of the test (no `sudo`, no `runuser`: the
//! user of the test is the user of the service). What a script does inside the folder of the proxy is what is looked at: it goes through
//! `AS`, and a folder of the proxy that is a link stops it before anything is written.

use std::{
    fs,
    io::Write as _,
    os::unix::fs::{symlink, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use azul_crypto::rng::testing::SeqRng;
use azul_storage::testing::TempDir;
use azworkspace_core::ssh::Output;

use crate::{
    certs::remote_cert::cert_script,
    connect::{remote_connect::connect_script, Bundle},
    issue::remote_issue::apply_script,
    place::{Place, Source},
    push::remote_push::accept_script,
    remote::{privilege_line, script_failure, FILE_FUNCTIONS},
    unit::Instance,
};

/// What a script said and how it ended.
pub struct Ran {
    pub status: i32,
    pub stdout: String,
    pub stderr: String,
}

/// `sh -s` with `script` on the standard input.
pub fn run(script: &str) -> Ran {
    let mut child = Command::new("sh").arg("-s").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    Ran { status: out.status.code().unwrap_or(-1), stdout: String::from_utf8_lossy(&out.stdout).to_string(), stderr: String::from_utf8_lossy(&out.stderr).to_string() }
}

/// The script as it runs on the computer of a test: `SUDO` and `AS` are empty (the user of the test is the user of the service),
/// the folder of the proxy is `root` and the program of the proxy is `bin`.
pub fn as_this_user(script: &str, user: &str, root: &Path, bin: &Path) -> String {
    let line = privilege_line(user);
    assert!(script.contains(&line), "the script has the lines that set SUDO and AS:\n{script}");
    let text = script.replacen(&line, "SUDO=''\nAS=''\n", 1);
    let lines: Vec<String> = text
        .lines()
        .map(|line| {
            if line.starts_with("ROOT=") {
                format!("ROOT={}", root.display())
            } else if line.starts_with("BIN=") {
                format!("BIN={}", bin.display())
            } else {
                line.to_string()
            }
        })
        .collect();
    format!("{}\n", lines.join("\n"))
}

/// A tree of a test: the folder of the proxy with its `sites`, a program that is there, and a folder outside the tree.
struct Tree {
    _dir: TempDir,
    root: PathBuf,
    bin: PathBuf,
    outside: PathBuf,
}

fn tree() -> Tree {
    let dir = TempDir::new("azproxy-shells");
    let root = dir.path().join("proxy");
    let outside = dir.path().join("outside");
    fs::create_dir_all(root.join("sites")).unwrap();
    fs::create_dir_all(&outside).unwrap();
    let bin = dir.path().join("azproxy");
    fs::write(&bin, "#!/bin/sh\necho \"state  serving\"\necho \"note  version 1 is live\"\nexit 0\n").unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    Tree { _dir: dir, root, bin, outside }
}

fn entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir).unwrap().flatten().map(|entry| entry.file_name().to_string_lossy().to_string()).collect();
    names.sort();
    names
}

fn rng() -> SeqRng {
    SeqRng::new(&[0xab; 64])
}

fn folder_bundle() -> Bundle {
    Bundle { place: Place { source: Source::Folder("/srv/drive".into()), object: "a.sdt".to_string(), publisher: None }, drive_json: None, drive: None }
}

/// The four scripts of the commands that write inside the folder of the proxy, for the site `pages.test`.
fn scripts(tree: &Tree) -> Vec<(&'static str, String)> {
    let user = Instance::default().user();
    let stage = tree.root.parent().unwrap().join("stage-1");
    fs::create_dir_all(&stage).unwrap();
    fs::write(stage.join("push.sdt"), b"a file").unwrap();
    let instance = Instance::default();
    vec![
        ("connect", as_this_user(&connect_script(&folder_bundle(), Some("pages.test"), &instance, &mut rng()).unwrap(), &user, &tree.root, &tree.bin)),
        ("cert", as_this_user(&cert_script(b"-----BEGIN CERTIFICATE-----\n", "ab", Some("pages.test"), &instance, &mut rng()).unwrap(), &user, &tree.root, &tree.bin)),
        ("push", as_this_user(&accept_script(&stage.display().to_string(), &instance, Some("pages.test"), &[], false).unwrap(), &user, &tree.root, &tree.bin)),
        ("records", as_this_user(&apply_script("azproxy-records 1\n{}\nsig 00\n", &instance, false, &mut rng()).unwrap(), &user, &tree.root, &tree.bin)),
    ]
}

#[test]
fn a_site_folder_that_is_a_link_stops_every_script_before_it_writes_anything() {
    for name in ["connect", "cert", "push", "records"] {
        let tree = tree();
        let all = scripts(&tree);
        let script = &all.iter().find(|(have, _)| *have == name).unwrap().1;
        if name == "records" {
            symlink(&tree.outside, tree.root.join("control")).unwrap();
        } else {
            symlink(&tree.outside, tree.root.join("sites").join("pages.test")).unwrap();
        }
        let ran = run(script);
        assert_eq!(ran.status, 46, "{name}: {}", ran.stderr);
        assert!(ran.stderr.contains("AZ-ERROR=link") && ran.stderr.contains("AZ-LINK="), "{name}: {}", ran.stderr);
        assert!(entries(&tree.outside).is_empty(), "{name}: nothing was written through the link: {:?}", entries(&tree.outside));
        let failure = script_failure(&Output { code: ran.status, stderr: ran.stderr.clone(), ..Output::default() }, name);
        assert_eq!(failure.code, "link", "{name}");
        assert!(failure.message.contains("is a link") && failure.message.contains(if name == "records" { "/control" } else { "/sites/pages.test" }), "{name}: {}", failure.message);
    }
}

#[test]
fn the_folder_of_the_proxy_and_its_sites_folder_that_are_links_stop_the_scripts_too() {
    for which in ["root", "sites"] {
        let tree = tree();
        if which == "root" {
            let real = tree.root.parent().unwrap().join("real");
            fs::rename(&tree.root, &real).unwrap();
            symlink(&real, &tree.root).unwrap();
        } else {
            fs::remove_dir(tree.root.join("sites")).unwrap();
            symlink(&tree.outside, tree.root.join("sites")).unwrap();
        }
        for (name, script) in scripts(&tree) {
            if which == "sites" && name == "records" {
                continue;
            }
            let ran = run(&script);
            assert_eq!(ran.status, 46, "{which} {name}: {}", ran.stderr);
            assert!(ran.stderr.contains("AZ-ERROR=link"), "{which} {name}: {}", ran.stderr);
            assert!(entries(&tree.outside).is_empty(), "{which} {name}: {:?}", entries(&tree.outside));
        }
    }
}

#[test]
fn without_a_link_the_script_writes_the_files_of_the_site_in_its_folder_whole() {
    let tree = tree();
    let ran = run(&as_this_user(&connect_script(&folder_bundle(), Some("pages.test"), &Instance::default(), &mut rng()).unwrap(), &Instance::default().user(), &tree.root, &tree.bin).replace("$SUDO systemctl restart azproxy.service\n", ""));
    let site = tree.root.join("sites").join("pages.test");
    assert_eq!(ran.status, 0, "{}", ran.stderr);
    assert!(ran.stdout.contains("AZ-STATUS=serving\n") && ran.stdout.contains("AZ-SITE=pages.test\n"), "{}", ran.stdout);
    assert_eq!(fs::read_to_string(site.join("place.txt")).unwrap(), "azproxy-place 1\nfolder /srv/drive\nobject a.sdt\nfollow latest\n");
    assert_eq!(fs::metadata(site.join("place.txt")).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(fs::metadata(&site).unwrap().permissions().mode() & 0o777, 0o700);
    assert_eq!(fs::metadata(site.join("state")).unwrap().permissions().mode() & 0o777, 0o700);
    assert_eq!(entries(&site), ["place.txt", "state"], "no half-written file is left");
    assert!(entries(&tree.outside).is_empty());
}

#[test]
fn every_step_that_names_a_path_in_the_folder_of_the_proxy_goes_through_as() {
    let tree = tree();
    let log = tree.root.parent().unwrap().join("as.log");
    let fake = tree.root.parent().unwrap().join("fake-as");
    fs::write(&fake, format!("#!/bin/sh\necho \"$1\" >> '{}'\nexec \"$@\"\n", log.display())).unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let ran = run(&format!(
        "set -eu\nSUDO=''\nAS='{}'\nROOT={}\n{FILE_FUNCTIONS}az_dir \"$ROOT/a\" \"$ROOT/a/b\"\necho one | az_put 0600 \"$ROOT/a/b/file\"\necho two | az_put 0600 \"$ROOT/a/b/file\"\naz_rm \"$ROOT/a/b/file\" \"$ROOT/a/none\"\n",
        fake.display(),
        tree.root.display()
    ));
    assert_eq!(ran.status, 0, "{}", ran.stderr);
    let seen: Vec<String> = fs::read_to_string(&log).unwrap().lines().map(str::to_string).collect();
    assert_eq!(seen, ["install", "sh", "sh", "rm"], "the folders, the two files and the removal each went through AS");
    assert_eq!(entries(&tree.root.join("a").join("b")), Vec::<String>::new(), "the file is gone and no half-written file is left");
}

#[test]
fn a_file_that_is_put_again_is_replaced_whole_and_keeps_its_mode() {
    let tree = tree();
    let ran = run(&format!(
        "set -eu\nSUDO=''\nAS=''\nROOT={}\n{FILE_FUNCTIONS}az_dir \"$ROOT/x\"\necho first | az_put 0640 \"$ROOT/x/f\"\necho second | az_put 0600 \"$ROOT/x/f\"\n",
        tree.root.display()
    ));
    assert_eq!(ran.status, 0, "{}", ran.stderr);
    let file = tree.root.join("x").join("f");
    assert_eq!(fs::read_to_string(&file).unwrap(), "second\n");
    assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(entries(&tree.root.join("x")), ["f"]);
}

/// The lines of a script that name a path of the folder of the proxy (`$ROOT`) and start with `$SUDO` and a command that writes.
fn writes_as_root(script: &str) -> Vec<String> {
    script
        .lines()
        .filter(|line| line.contains("$ROOT") && ["$SUDO install", "$SUDO mv", "$SUDO rm", "$SUDO chown", "$SUDO cp", "$SUDO tee", "$SUDO mkdir", "$SUDO sed -i"].iter().any(|start| line.trim_start().starts_with(start)))
        .map(str::to_string)
        .collect()
}

#[test]
fn no_script_that_writes_in_the_folder_of_the_proxy_does_it_as_root() {
    let tree = tree();
    for (name, script) in scripts(&tree) {
        assert!(writes_as_root(&script).is_empty(), "{name}: {:?}", writes_as_root(&script));
        assert!(script.contains("az_put") || script.contains("az_dir"), "{name}: the folder of the proxy is written through the functions");
    }
    assert_eq!(writes_as_root("$SUDO install -m 0600 a \"$ROOT/x\"\n"), ["$SUDO install -m 0600 a \"$ROOT/x\""], "the check finds what it looks for");
}
