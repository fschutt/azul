use std::{
    fs,
    path::{Path, PathBuf},
};

use super::*;
use crate::scratch::Scratch;

const SHA: &str = "d97f6cf3dcda8aac8401ffc168b0e6b6debb387a10816752e40e4bc88de33fa2";
const SHA_ARM: &str = "2c80687029b236cb3db838be270e061391b6cee0bf32ac9aa303a3f15c405152";

fn folder(name: &str) -> Scratch {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/azci-nodejs-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    Scratch::new(folder)
}

/// A manifest with the row `node22` made from the given fields.
fn manifest(file: &str, url: &str, sha: &str) -> String {
    format!(r#"{{"node22": {{"version": "22.24.0", "linux_amd64_file": "{file}", "linux_amd64_url": "{url}", "linux_amd64_sha256": "{sha}"}}}}"#)
}

#[test]
fn the_manifest_pins_one_archive_for_each_major_version_for_linux_x86_64() {
    let pins: Vec<Pin> = MAJORS.iter().map(|major| pin_of(crate::runtime::MANIFEST, *major, "linux_amd64").unwrap()).collect();
    let new = "e18f625c59096773a08eabc889e41a9b44a265478ca3ad36441b66f8216dde17";
    for (pin, major, version, sha) in [(&pins[0], 24, "24.24.0", new), (&pins[1], 22, "22.24.0", SHA)] {
        assert_eq!((pin.major, pin.version.as_str(), pin.sha256.as_str()), (major, version, sha));
        assert_eq!(pin.file, format!("node-v{version}-linux-x64.tar.xz"));
        assert_eq!(pin.url, format!("https://nodejs.org/dist/v{version}/node-v{version}-linux-x64.tar.xz"));
        assert_eq!(pin.top(), format!("node-v{version}-linux-x64"));
        assert_eq!(pin.program(Path::new("/store")), PathBuf::from(format!("/store/node{major}/node-v{version}-linux-x64/bin/node")));
    }
    assert_eq!(platform_key("linux", "x86_64"), Some("linux_amd64"));
    for (os, arch) in [("linux", "riscv64"), ("macos", "aarch64"), ("macos", "x86_64"), ("windows", "x86_64"), ("windows", "aarch64")] {
        assert_eq!(platform_key(os, arch), None, "{os} {arch}");
    }
    assert!(pin_of(crate::runtime::MANIFEST, 22, "darwin_arm64").unwrap_err().contains("darwin_arm64_file is missing"));
    // the row of another major version
    assert_eq!(pin_of(&crate::runtime::MANIFEST.replace("\"24.24.0\"", "\"22.24.0\""), 24, "linux_amd64").unwrap_err(), "tools.json node24: version is a version of Node 24");
}

#[test]
fn the_manifest_pins_the_same_versions_for_linux_aarch64() {
    assert_eq!(platform_key("linux", "aarch64"), Some("linux_aarch64"));
    let digests = [(24, "24.24.0", "1d72b6c0f94bed300f455af7a57c373b1b899cf6768c51176b336a200db5de31"), (22, "22.24.0", SHA_ARM)];
    assert_eq!(digests.map(|(major, ..)| major), MAJORS);
    for (major, version, sha256) in digests {
        let pin = pin_of(crate::runtime::MANIFEST, major, "linux_aarch64").unwrap();
        assert_eq!((pin.version.as_str(), pin.sha256.as_str()), (version, sha256));
        assert_eq!(pin.url, format!("https://nodejs.org/dist/v{version}/node-v{version}-linux-arm64.tar.xz"));
        assert_eq!(pin.program(Path::new("/store")), PathBuf::from(format!("/store/node{major}/node-v{version}-linux-arm64/bin/node")));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn this_machine_takes_the_archives_of_its_own_processor() {
    let named = match std::env::consts::ARCH {
        "x86_64" => "linux-x64",
        "aarch64" => "linux-arm64",
        other => {
            assert!(pins_here(crate::runtime::MANIFEST).unwrap_err().contains(other));
            return;
        }
    };
    let pins = pins_here(crate::runtime::MANIFEST).unwrap();
    assert_eq!(pins.iter().map(|pin| pin.major).collect::<Vec<_>>(), MAJORS);
    assert!(pins.iter().all(|pin| pin.file.contains(named)), "{pins:?}");
}

#[test]
fn a_pin_is_an_archive_of_nodejs_org_with_a_plain_file_name_and_a_sha256_in_lower_case_hex() {
    let url = "https://nodejs.org/dist/v22.24.0/node-v22.24.0-linux-x64.tar.xz";
    let file = "node-v22.24.0-linux-x64.tar.xz";
    assert!(pin_of(&manifest(file, url, SHA), 22, "linux_amd64").is_ok());
    let other_host = "https://example.org/dist/v22.24.0/node-v22.24.0-linux-x64.tar.xz";
    let other_file = "https://nodejs.org/dist/v22.24.0/node-v22.24.0-linux-arm64.tar.xz";
    for (file, url, sha, said) in [
        (file, other_host, SHA, "an address of https://nodejs.org/dist/ that ends in the file name"),
        (file, other_file, SHA, "an address of https://nodejs.org/dist/ that ends in the file name"),
        ("../node.tar.xz", url, SHA, "a file name that ends in .tar.xz"),
        ("node.tar.gz", url, SHA, "a file name that ends in .tar.xz"),
        (file, url, &SHA.to_uppercase(), "64 lower-case hex digits"),
        (file, url, &SHA[1..], "64 lower-case hex digits"),
    ] {
        let why = pin_of(&manifest(file, url, sha), 22, "linux_amd64").unwrap_err();
        assert!(why.contains(said), "{file} {url} {sha}: {why}");
    }
    assert!(pin_of("{}", 22, "linux_amd64").unwrap_err().contains("the row node22 is missing"));
    assert!(pin_of("[", 22, "linux_amd64").unwrap_err().starts_with("tools.json: "));
}

#[test]
fn the_answer_of_node_version_is_ready_for_its_major_version_and_unclear_when_it_is_no_version() {
    assert_eq!(version_of("v22.24.0\n"), Some([22, 24, 0]));
    assert_eq!(version_of("22.24.0"), Some([22, 24, 0]));
    assert_eq!(version_of("v24.0.0-nightly20261201abc"), Some([24, 0, 0]));
    assert_eq!(version_of("v22.24"), None);
    assert_eq!(version_of("v22.24.0.1"), None);
    assert_eq!(version_of("node: command found"), None);
    assert_eq!(judge("v22.24.0\n", 22), Seen::Ready("v22.24.0".to_string()));
    assert_eq!(judge("v22.0.0", 22), Seen::Ready("v22.0.0".to_string()));
    assert_eq!(judge("v23.1.0", 22), Seen::Other("v23.1.0".to_string()));
    assert_eq!(judge("v18.19.1\n", 22), Seen::Other("v18.19.1".to_string()));
    assert_eq!(judge("v21.99.99", 22), Seen::Other("v21.99.99".to_string()));
    assert_eq!(judge("a message", 22), Seen::Unclear("a message".to_string()));
    assert_eq!(judge(&"x".repeat(500), 22), Seen::Unclear("x".repeat(80)));
}

#[test]
fn a_folder_holds_the_pinned_archive_when_its_digest_file_names_the_pin_and_the_program_is_there() {
    let pin = pin_of(crate::runtime::MANIFEST, 22, "linux_amd64").unwrap();
    let store = folder("own");
    let program = pin.program(&store);
    fs::create_dir_all(program.parent().unwrap()).unwrap();
    assert!(!own_copy_is_pinned(&store, &pin), "the folder is empty");
    fs::write(pin.folder(&store).join(DIGEST_FILE), format!("{SHA}  {}\n", pin.file)).unwrap();
    assert!(!own_copy_is_pinned(&store, &pin), "the digest is there and the program is missing");
    fs::write(&program, "program").unwrap();
    assert!(own_copy_is_pinned(&store, &pin));
    fs::write(pin.folder(&store).join(DIGEST_FILE), format!("{}  {}\n", "0".repeat(64), pin.file)).unwrap();
    assert!(!own_copy_is_pinned(&store, &pin), "another digest is another archive");
}

/// The bytes of the archive of the tests.
const ARCHIVE: &[u8] = b"the bytes of an archive";

/// The digest of the bytes of the archive of the tests.
fn archive_digest(root: &Path) -> String {
    let file = root.join("digest-of");
    fs::create_dir_all(root).unwrap();
    fs::write(&file, ARCHIVE).unwrap();
    runtime::sha256(&file).unwrap()
}

/// What the fetch of a test writes: the bytes of the archive.
fn write_archive(_: &Pin, to: &Path) -> Result<(), String> {
    fs::write(to, ARCHIVE).map_err(|e| e.to_string())
}

/// A pin for the archive of the tests, and a `tar` that makes the tree of the archive with wide modes (the modes of an archive that was
/// made with a umask of 000) and writes down what it was asked and how many entries the folder held.
#[cfg(unix)]
fn rig(root: &Path) -> (Pin, Host, PathBuf) {
    let record = root.join("record");
    fs::create_dir_all(&record).unwrap();
    let script = root.join("fake-tar");
    let text = format!(
        r#"#!/bin/sh
if [ "$1" = "--version" ]; then echo "bsdtar 3.7.0 - libarchive 3.7.0 zlib/1.3 liblzma/5.4.5"; exit 0; fi
echo "$@" > "{record}/args"
umask 000
into=""
while [ $# -gt 0 ]; do if [ "$1" = "-C" ]; then into="$2"; fi; shift; done
ls -A "$into" | wc -l | tr -d ' ' > "{record}/entries"
top="$into/node-v22.24.0-linux-x64"
mkdir -p "$top/bin" "$top/lib/node_modules/npm/bin" "$top/lib/node_modules/corepack/dist" "$top/include"
printf 'node program' > "$top/bin/node"; chmod 775 "$top/bin/node"
printf 'cli' > "$top/lib/node_modules/npm/bin/npm-cli.js"; chmod 664 "$top/lib/node_modules/npm/bin/npm-cli.js"
printf 'corepack' > "$top/lib/node_modules/corepack/dist/corepack.js"; chmod 775 "$top/lib/node_modules/corepack/dist/corepack.js"
printf 'header' > "$top/include/node.h"; chmod 664 "$top/include/node.h"
ln -s ../lib/node_modules/npm/bin/npm-cli.js "$top/bin/npm"
"#,
        record = record.display()
    );
    crate::scratch::write_exe(&script, &text).unwrap();
    let pin = Pin {
        version: "22.24.0".to_string(),
        major: 22,
        file: "node-v22.24.0-linux-x64.tar.xz".to_string(),
        url: "https://nodejs.org/dist/v22.24.0/node-v22.24.0-linux-x64.tar.xz".to_string(),
        sha256: archive_digest(&root.join("digest")),
    };
    (pin, Host { tar: script.display().to_string(), path: vec![PathBuf::from("/usr/bin"), PathBuf::from("/bin")] }, record)
}

#[cfg(unix)]
fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::symlink_metadata(path).unwrap().permissions().mode() & 0o7777
}

#[cfg(unix)]
#[test]
fn an_archive_of_the_pinned_digest_is_unpacked_into_an_empty_folder_and_each_mode_is_set_explicitly() {
    let root = folder("install");
    let (pin, host, record) = rig(&root);
    let store = root.join("store");
    let program = install(&store, &pin, &host, &write_archive).unwrap();
    assert_eq!(program, pin.program(&store));
    assert!(program.is_file());
    let asked = fs::read_to_string(record.join("args")).unwrap();
    assert!(asked.starts_with("-xJf ") && asked.contains(" -C ") && asked.trim_end().ends_with("--no-same-owner"), "{asked}");
    assert_eq!(fs::read_to_string(record.join("entries")).unwrap().trim(), "0", "the folder of the unpack was empty");
    let folder = pin.folder(&store);
    let top = folder.join(pin.top());
    for path in [&folder, &top, &top.join("bin"), &top.join("include"), &top.join("lib/node_modules/npm/bin")] {
        assert_eq!(mode(path), 0o700, "{}", path.display());
    }
    // a program: below bin/, or a file that the archive made runnable
    for path in [top.join("bin/node"), top.join("lib/node_modules/npm/bin/npm-cli.js"), top.join("lib/node_modules/corepack/dist/corepack.js")] {
        assert_eq!(mode(&path), 0o700, "{}", path.display());
    }
    assert_eq!(mode(&top.join("include/node.h")), 0o600);
    assert_eq!(fs::read_link(top.join("bin/npm")).unwrap(), Path::new("../lib/node_modules/npm/bin/npm-cli.js"));
    for file in [DIGEST_FILE, TREE_FILE] {
        assert_eq!(mode(&folder.join(file)), 0o600, "{file}");
    }
    let mut names: Vec<String> = fs::read_dir(&folder).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names, vec![DIGEST_FILE.to_string(), pin.top().to_string(), TREE_FILE.to_string()], "the scratch folder is gone");
    assert_eq!(verified_program(&store, &pin).unwrap(), program);
    // a second install replaces the copy that the folder holds
    fs::write(top.join("stale"), "left over").unwrap();
    install(&store, &pin, &host, &write_archive).unwrap();
    assert!(!top.join("stale").exists());
    assert_eq!(verified_program(&store, &pin).unwrap(), program);
}

#[cfg(target_os = "linux")]
#[test]
fn a_tar_that_is_open_for_writing_is_probed_when_the_writer_is_done() {
    use std::{io::Write, os::unix::fs::PermissionsExt};
    let root = folder("busy-tar");
    fs::create_dir_all(&root).unwrap();
    let script = root.join("fake-tar");
    let mut writer = fs::File::create(&script).unwrap();
    writer.write_all(b"#!/bin/sh\necho 'bsdtar 3.7.0 - libarchive 3.7.0 zlib/1.3 liblzma/5.4.5'\n").unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let release = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(200));
        drop(writer);
    });
    let host = Host { tar: script.display().to_string(), path: Vec::new() };
    let blocker = archive_blocker(&host);
    release.join().unwrap();
    assert_eq!(blocker, None);
}

#[cfg(unix)]
#[test]
fn an_archive_of_another_digest_stays_packed() {
    let root = folder("digest");
    let (pin, host, record) = rig(&root);
    let store = root.join("store");
    let other = |_: &Pin, to: &Path| fs::write(to, b"the bytes of another archive").map_err(|e| e.to_string());
    let why = install(&store, &pin, &host, &other).unwrap_err();
    assert!(why.contains(&pin.sha256) && why.contains("the archive has the digest") && why.ends_with("the archive stays packed"), "{why}");
    assert!(!record.join("args").exists(), "tar stayed unstarted");
    let folder = pin.folder(&store);
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 0, "the folder is empty");
    assert!(!own_copy_is_pinned(&store, &pin));
    assert!(verified_program(&store, &pin).unwrap_err().contains("lacks the unpacked archive"));
    let broken = |_: &Pin, _: &Path| Err("the address is unreachable".to_string());
    assert_eq!(install(&store, &pin, &host, &broken).unwrap_err(), "the address is unreachable");
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn the_digest_of_the_tree_follows_each_name_mode_content_and_link_of_the_unpacked_folder() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let root = folder("tree");
    let (pin, host, _) = rig(&root);
    let store = root.join("store");
    install(&store, &pin, &host, &write_archive).unwrap();
    let top = pin.folder(&store).join(pin.top());
    let said = |store: &Path| verified_program(store, &pin).unwrap_err();
    let header = fs::read(top.join("include/node.h")).unwrap();
    // the content of a program, with the same size
    let program = top.join("bin/node");
    fs::write(&program, "node PROGRAM").unwrap();
    assert!(said(&store).contains("the tree has the digest"), "content");
    fs::write(&program, "node program").unwrap();
    assert!(verified_program(&store, &pin).is_ok());
    // a mode
    fs::set_permissions(top.join("include/node.h"), fs::Permissions::from_mode(0o644)).unwrap();
    assert!(said(&store).contains("the tree has the digest"), "mode");
    fs::set_permissions(top.join("include/node.h"), fs::Permissions::from_mode(0o600)).unwrap();
    assert!(verified_program(&store, &pin).is_ok());
    // a file that is added and one that is taken away
    fs::write(top.join("include/added.h"), "x").unwrap();
    assert!(said(&store).contains("the tree has the digest"), "added");
    fs::remove_file(top.join("include/added.h")).unwrap();
    fs::remove_file(top.join("include/node.h")).unwrap();
    assert!(said(&store).contains("the tree has the digest"), "removed");
    fs::write(top.join("include/node.h"), &header).unwrap();
    fs::set_permissions(top.join("include/node.h"), fs::Permissions::from_mode(0o600)).unwrap();
    assert!(verified_program(&store, &pin).is_ok());
    // the target of a link
    fs::remove_file(top.join("bin/npm")).unwrap();
    symlink("../lib/node_modules/npm/bin/other.js", top.join("bin/npm")).unwrap();
    assert!(said(&store).contains("the tree has the digest"), "link");
}

/// A program of a test: the shell script `body` in the file `name` of `folder`.
#[cfg(unix)]
fn program(folder: &Path, name: &str, body: &str) -> PathBuf {
    fs::create_dir_all(folder).unwrap();
    let file = folder.join(name);
    crate::scratch::write_exe(&file, &format!("#!/bin/sh\n{body}\n")).unwrap();
    file
}

#[cfg(unix)]
#[test]
fn a_node_whose_tar_lacks_xz_gets_the_blocker_and_the_fetch_stays_unstarted() {
    use std::cell::Cell;
    let root = folder("xz");
    let (pin, mut host, _) = rig(&root);
    let gnu = program(&root.join("gnu"), "tar", "echo 'tar (GNU tar) 1.35'");
    let path = root.join("path");
    fs::create_dir_all(&path).unwrap();
    host.tar = gnu.display().to_string();
    host.path = vec![path.clone(), PathBuf::from("/usr/bin"), PathBuf::from("/bin")].into_iter().filter(|folder| !folder.join("xz").exists()).collect();
    assert_eq!(archive_blocker(&host).as_deref(), Some("xz is missing for the archive of Node"));
    let fetched = Cell::new(0);
    let fetch = |pin: &Pin, to: &Path| {
        fetched.set(fetched.get() + 1);
        write_archive(pin, to)
    };
    let store = root.join("store");
    assert_eq!(install(&store, &pin, &host, &fetch).unwrap_err(), XZ_BLOCKER);
    assert_eq!(fetched.get(), 0, "the archive stays unfetched");
    assert!(!pin.folder(&store).exists());
    // the program xz on the path of the node is what a GNU tar needs
    program(&path, "xz", "exit 0");
    assert_eq!(archive_blocker(&host), None);
    // a bsdtar holds liblzma
    host.path = Vec::new();
    host.tar = rig(&root.join("again")).1.tar;
    assert_eq!(archive_blocker(&host), None);
    // a node whose tar is absent
    host.tar = root.join("absent-tar").display().to_string();
    assert_eq!(archive_blocker(&host).as_deref(), Some("tar is missing for the archive of Node"));
}

#[cfg(unix)]
#[test]
fn a_tar_that_fails_to_start_xz_ends_the_install_with_the_same_blocker() {
    let root = folder("xz-late");
    let (pin, mut host, _) = rig(&root);
    host.tar = program(
        &root.join("late"),
        "tar",
        "if [ \"$1\" = \"--version\" ]; then echo 'bsdtar 3.7.0 liblzma/5.4.5'; exit 0; fi\necho 'tar (child): xz: Cannot exec: No such file or directory' >&2\nexit 2",
    )
    .display()
    .to_string();
    let store = root.join("store");
    assert_eq!(install(&store, &pin, &host, &write_archive).unwrap_err(), XZ_BLOCKER);
    assert_eq!(fs::read_dir(pin.folder(&store)).unwrap().count(), 0, "the scratch folder is gone");
    host.tar = program(&root.join("other"), "tar", "if [ \"$1\" = \"--version\" ]; then echo 'bsdtar 3.7.0 liblzma/5.4.5'; exit 0; fi\necho 'tar: Unexpected EOF in archive' >&2\nexit 2")
        .display()
        .to_string();
    let why = install(&store, &pin, &host, &write_archive).unwrap_err();
    assert!(why.contains("failed to unpack") && why.contains("Unexpected EOF in archive"), "{why}");
}
