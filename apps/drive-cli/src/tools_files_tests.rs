//! `put`, `get`, `ls` and `rm` through the program's own entry, against a folder as the drive.

use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};

use azul_storage::{Credentials, Drive, DriveError, LocalDrive};

use crate::{
    link::DriveLink,
    tools_harness::{mode_of, World},
    upload::{Handle, Opener},
};

fn dump() -> Vec<u8> {
    let mut data = Vec::new();
    for row in 0..4000u32 {
        data.extend_from_slice(format!("INSERT INTO orders VALUES ({row}, 'row {row}');\n").as_bytes());
    }
    data
}

fn sealed_world(name: &str) -> World {
    let mut world = World::new(name);
    world.keygen("backups");
    world
}

#[test]
fn a_stream_is_sealed_on_put_and_opened_on_get() {
    let mut w = sealed_world("files-roundtrip");
    let data = dump();
    let put = w.run(&["put", "-", "backups/db/2026-12-09.dump", "--kind", "pgdump"], &data);
    assert_eq!(put.code, 0, "{}", put.stderr);
    assert!(put.stdout.is_empty(), "the answer of put is on stderr, stdout stays free");
    assert!(put.stderr.contains("sealed to key"), "{}", put.stderr);
    assert!(put.stderr.contains("sha256"), "{}", put.stderr);

    let stored = fs::read(w.bucket.join("backups/db/2026-12-09.dump")).unwrap();
    assert_eq!(&stored[..4], b"AZBK", "what is on the drive is the sealed stream");
    assert!(stored.len() < data.len() / 3, "a dump is compressed before it is sealed");
    assert!(!stored.windows(16).any(|w| w == &data[..16]), "the plain text is not in the object");

    let out = w.path("restored.dump");
    let get = w.run(&["get", "backups/db/2026-12-09.dump", &out.display().to_string()], b"");
    assert_eq!(get.code, 0, "{}", get.stderr);
    assert_eq!(fs::read(&out).unwrap(), data);
    assert_eq!(mode_of(&out), 0o600, "a restored dump is private");
    assert!(get.stderr.contains("opened and checked"), "{}", get.stderr);

    let to_stdout = w.run(&["get", "backups/db/2026-12-09.dump", "-"], b"");
    assert_eq!(to_stdout.code, 0, "{}", to_stdout.stderr);
    assert_eq!(to_stdout.stdout, data, "get - writes the plain bytes to stdout");
}

#[test]
fn the_record_inside_the_object_says_what_it_is() {
    let mut w = sealed_world("files-record");
    assert_eq!(w.run(&["put", "-", "backups/db/a.dump", "--kind", "pgdump", "--json"], b"x").code, 0);
    let got = w.run(&["get", "backups/db/a.dump", "-", "--json"], b"");
    assert_eq!(got.code, 0, "{}", got.stderr);
    assert_eq!(got.stdout, b"x", "with --json and - the data stays alone on stdout");
    let summary: serde_json::Value = serde_json::from_str(got.stderr.trim()).unwrap();
    assert_eq!(summary["meta"]["set"], "db");
    assert_eq!(summary["meta"]["kind"], "pgdump");
    assert_eq!(summary["meta"]["engine"], "stdin");
    assert_eq!(summary["meta"]["host"], "db1");
    assert_eq!(summary["meta"]["created"], crate::tools_harness::NOW);
    assert_eq!(summary["sealed"], true);
}

#[test]
fn a_file_goes_under_a_folder_name_with_its_own_name() {
    let mut w = sealed_world("files-folder-name");
    let report = w.write("report.pdf", b"%PDF-1.7 not really");
    let put = w.run(&["put", &report.display().to_string(), "reports/"], b"");
    assert_eq!(put.code, 0, "{}", put.stderr);
    assert!(w.bucket.join("reports/report.pdf").is_file());

    let stdin = w.run(&["put", "-", "reports/"], b"data");
    assert_eq!(stdin.code, 64, "standard input has no file name: {}", stdin.stderr);
}

#[test]
fn put_without_a_public_key_is_refused_unless_plain() {
    let mut w = World::new("files-no-recipient");
    let refused = w.run(&["put", "-", "a/b"], b"data");
    assert_eq!(refused.code, 78);
    assert!(refused.stderr.contains("no public key"), "{}", refused.stderr);
    assert!(!w.bucket.join("a/b").exists());

    let plain = w.run(&["put", "-", "a/b", "--plain"], b"abc");
    assert_eq!(plain.code, 0, "{}", plain.stderr);
    assert_eq!(fs::read(w.bucket.join("a/b")).unwrap(), b"abc");
    assert!(plain.stderr.contains("not sealed"), "{}", plain.stderr);

    let got = w.run(&["get", "a/b", "-"], b"");
    assert_eq!(got.stdout, b"abc");
}

#[test]
fn a_sealed_object_needs_its_secret_key_and_a_refused_get_leaves_nothing() {
    let mut w = sealed_world("files-secret");
    assert_eq!(w.run(&["put", "-", "s/a", "--plain"], b"p").code, 0);
    assert_eq!(w.run(&["put", "-", "s/b"], b"secret data").code, 0);
    let target = w.path("out.bin");
    let target_arg = target.display().to_string();

    w.parts.vars.remove("AZDRIVE_SECRET_FILE");
    let none = w.run(&["get", "s/b", &target_arg], b"");
    assert_eq!(none.code, 77, "{}", none.stderr);
    assert!(none.stderr.contains("--secret-file"), "{}", none.stderr);
    assert!(!target.exists());

    let other_dir = w.path("other");
    let made = w.run(&["keygen", "other", "--dir", &other_dir.display().to_string()], b"");
    assert_eq!(made.code, 0);
    let other_key = other_dir.join("other.key");
    let wrong = w.run(&["get", "s/b", &target_arg, "--secret-file", &other_key.display().to_string()], b"");
    assert_eq!(wrong.code, 77, "{}", wrong.stderr);
    assert!(!target.exists());

    let raw = w.run(&["get", "s/b", &target_arg, "--raw"], b"");
    assert_eq!(raw.code, 0, "{}", raw.stderr);
    assert_eq!(&fs::read(&target).unwrap()[..4], b"AZBK", "--raw writes the sealed bytes");
}

#[test]
fn an_object_that_was_changed_is_refused_and_no_file_is_left() {
    let mut w = sealed_world("files-tamper");
    let data: Vec<u8> = (0..300_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
    assert_eq!(w.run(&["put", "-", "t/a", "--compress", "none"], &data).code, 0);
    let path = w.bucket.join("t/a");
    let mut bytes = fs::read(&path).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0x40;
    fs::write(&path, &bytes).unwrap();

    let target = w.path("out.bin");
    let get = w.run(&["get", "t/a", &target.display().to_string()], b"");
    assert_eq!(get.code, 65, "{}", get.stderr);
    assert!(!target.exists());
    let leftovers: Vec<_> = fs::read_dir(w.path("")).unwrap().flatten().map(|e| e.file_name()).collect();
    assert!(
        leftovers.iter().all(|n| !n.to_string_lossy().contains("azdrive-part")),
        "no partial file: {leftovers:?}"
    );
}

#[test]
fn get_replaces_a_file_only_with_force() {
    let mut w = sealed_world("files-force");
    assert_eq!(w.run(&["put", "-", "f/a"], b"new").code, 0);
    let target = w.write("out.txt", b"old");
    let arg = target.display().to_string();
    let refused = w.run(&["get", "f/a", &arg], b"");
    assert_eq!(refused.code, 73, "{}", refused.stderr);
    assert_eq!(fs::read(&target).unwrap(), b"old");
    let forced = w.run(&["get", "f/a", &arg, "--force"], b"");
    assert_eq!(forced.code, 0, "{}", forced.stderr);
    assert_eq!(fs::read(&target).unwrap(), b"new");

    let folder = w.path("into");
    fs::create_dir_all(&folder).unwrap();
    let named = w.run(&["get", "f/a", &folder.display().to_string()], b"");
    assert_eq!(named.code, 0, "{}", named.stderr);
    assert_eq!(fs::read(folder.join("a")).unwrap(), b"new", "a folder as the target takes the object's own name");
}

#[test]
fn create_only_does_not_replace() {
    let mut w = sealed_world("files-create-only");
    assert_eq!(w.run(&["put", "-", "c/a", "--create-only"], b"one").code, 0);
    let second = w.run(&["put", "-", "c/a", "--create-only"], b"two");
    assert_eq!(second.code, 12, "{}", second.stderr);
    let got = w.run(&["get", "c/a", "-"], b"");
    assert_eq!(got.stdout, b"one");
    assert_eq!(w.run(&["put", "-", "c/a"], b"three").code, 0, "without the flag the object is replaced");
}

#[test]
fn local_files_that_are_not_there_or_are_folders_are_refused_with_code_2() {
    let mut w = sealed_world("files-refused");
    let missing = w.run(&["put", &w.path("nothing").display().to_string(), "x/y"], b"");
    assert_eq!(missing.code, 2, "{}", missing.stderr);
    let folder = w.run(&["put", &w.path("home").display().to_string(), "x/y"], b"");
    assert_eq!(folder.code, 2, "{}", folder.stderr);
    assert!(folder.stderr.contains("tar -C"), "it says how to send a folder: {}", folder.stderr);
    assert!(!w.bucket.join("x").exists());
}

#[test]
fn names_the_drive_keeps_for_itself_and_bad_names_are_refused() {
    let mut w = sealed_world("files-names");
    for name in [".azlin/drop/x", "/.azlin/x", "a/../b", "a/./b", "a\u{1}b"] {
        let out = w.run(&["put", "-", name, "--plain"], b"x");
        assert_eq!(out.code, 64, "{name:?}: {}", out.stderr);
    }
    let long = "n".repeat(1100);
    assert_eq!(w.run(&["put", "-", &long, "--plain"], b"x").code, 64, "a name over the cap is refused, never cut");
    assert_eq!(w.run(&["get", ".azlin/x", "-"], b"").code, 64);
    assert_eq!(w.run(&["rm", ".azlin/x"], b"").code, 64);
}

/// A source that gives some bytes and then fails, like a dump tool that dies.
struct Dies(usize);

impl Read for Dies {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.0 == 0 {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "the dump tool exited with status 1"));
        }
        let n = buf.len().min(self.0);
        buf[..n].fill(7);
        self.0 -= n;
        Ok(n)
    }
}

#[test]
fn a_source_that_dies_leaves_no_object_and_says_why() {
    let mut w = sealed_world("files-dies");
    let out = w.run_with(&["put", "-", "d/a"], &mut Dies(200_000));
    assert_eq!(out.code, 74, "{}", out.stderr);
    assert!(out.stderr.contains("the dump tool exited with status 1"), "{}", out.stderr);
    assert!(!w.bucket.join("d/a").exists());
    let ls = w.run(&["ls", "--recursive"], b"");
    assert_eq!(ls.out().trim(), "", "nothing was left on the drive");
}

#[test]
fn put_says_json_and_quiet() {
    let mut w = sealed_world("files-json");
    let data = vec![b'x'; 5000];
    let json = w.run(&["put", "-", "j/a", "--json"], &data);
    assert_eq!(json.code, 0, "{}", json.stderr);
    assert_eq!(json.stderr, "", "with --json nothing else is printed");
    let v = json.json();
    assert_eq!(v["ok"], true);
    assert_eq!(v["command"], "put");
    assert_eq!(v["path"], "j/a");
    assert_eq!(v["bytes"], 5000);
    assert_eq!(v["sealed"], true);
    assert_eq!(v["sha256"].as_str().unwrap().len(), 64);
    assert_eq!(v["key_id"].as_str().unwrap().len(), 32);

    let quiet = w.run(&["put", "-", "j/b", "-q"], &data);
    assert_eq!(quiet.code, 0);
    assert_eq!(quiet.stderr, "");
    assert_eq!(quiet.out(), "");
}

#[test]
fn a_failure_is_json_on_stdout_unless_stdout_is_the_data() {
    let mut w = sealed_world("files-json-fail");
    let target = w.path("x.bin").display().to_string();
    let failed = w.run(&["get", "no/such", &target, "--json"], b"");
    assert_eq!(failed.code, 66);
    let v = failed.json();
    assert_eq!(v["ok"], false);
    assert_eq!(v["exit"], 66);
    assert_eq!(v["code"], "not-found");
    assert_eq!(failed.stderr, "");

    let to_stdout = w.run(&["get", "no/such", "-", "--json"], b"");
    assert_eq!(to_stdout.code, 66);
    assert_eq!(to_stdout.stdout, b"", "stdout is the data and carries nothing else");
    assert!(to_stdout.stderr.contains("\"not-found\""), "{}", to_stdout.stderr);

    let human = w.run(&["get", "no/such", &target], b"");
    assert_eq!(human.code, 66);
    assert!(human.stderr.starts_with("azdrive: get:"), "{}", human.stderr);
}

#[test]
fn ls_shows_a_level_names_and_json() {
    let mut w = sealed_world("files-ls");
    for name in ["backups/db/a.dump", "backups/db/b.dump", "backups/web/c.tar", "notes.txt"] {
        assert_eq!(w.run(&["put", "-", name, "--plain"], b"12345").code, 0, "{name}");
    }
    let top = w.run(&["ls"], b"");
    assert_eq!(top.out(), "backups/\nnotes.txt\n");
    let level = w.run(&["ls", "backups"], b"");
    assert_eq!(level.out(), "backups/db/\nbackups/web/\n", "a name without a slash is a folder");
    let files = w.run(&["ls", "backups/db/"], b"");
    assert_eq!(files.out(), "backups/db/a.dump\nbackups/db/b.dump\n");
    let all = w.run(&["ls", "backups/", "--recursive"], b"");
    assert_eq!(all.out(), "backups/db/a.dump\nbackups/db/b.dump\nbackups/web/c.tar\n");

    let long = w.run(&["ls", "backups/db/", "--long"], b"");
    assert!(long.out().contains("5 B"), "{}", long.out());

    let json = w.run(&["ls", "backups/db/", "--json"], b"");
    let lines = json.json_lines();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["path"], "backups/db/a.dump");
    assert_eq!(lines[0]["size"], 5);
    assert_eq!(lines[0]["is_folder"], false);

    let none = w.run(&["ls", "nothing/"], b"");
    assert_eq!(none.code, 0);
    assert_eq!(none.out(), "");
}

#[test]
fn rm_removes_objects_and_asks_before_a_whole_prefix() {
    let mut w = sealed_world("files-rm");
    for name in ["r/a", "r/b", "r/sub/c", "keep"] {
        assert_eq!(w.run(&["put", "-", name, "--plain"], b"x").code, 0);
    }
    let one = w.run(&["rm", "r/a"], b"");
    assert_eq!(one.code, 0, "{}", one.stderr);
    assert!(one.stderr.contains("removed 1 object"), "{}", one.stderr);
    assert!(!w.bucket.join("r/a").exists());

    let missing = w.run(&["rm", "r/a"], b"");
    assert_eq!(missing.code, 66, "{}", missing.stderr);
    let forced = w.run(&["rm", "r/a", "--force"], b"");
    assert_eq!(forced.code, 0, "{}", forced.stderr);

    let ask = w.run(&["rm", "r/"], b"");
    assert_eq!(ask.code, 64, "{}", ask.stderr);
    assert!(ask.stderr.contains("--yes"), "{}", ask.stderr);
    assert!(w.bucket.join("r/b").exists(), "nothing was removed without --yes");

    let all = w.run(&["rm", "r", "--recursive", "--yes", "--json"], b"");
    assert_eq!(all.code, 0, "{}", all.stderr);
    let v = all.json();
    assert_eq!(v["removed"], 2);
    assert!(!w.bucket.join("r/b").exists() && !w.bucket.join("r/sub/c").exists());
    assert!(w.bucket.join("keep").exists());

    let many = w.run(&["rm", "keep", "never-there"], b"");
    assert_eq!(many.code, 66);
}

#[test]
fn the_prefix_of_the_login_is_put_in_front_and_taken_off_again() {
    let mut w = sealed_world("files-prefix");
    w.set("AZDRIVE_PREFIX", "team-1");
    assert_eq!(w.run(&["put", "-", "backups/a", "--plain"], b"x").code, 0);
    assert!(w.bucket.join("team-1/backups/a").is_file());
    let ls = w.run(&["ls", "--recursive"], b"");
    assert_eq!(ls.out(), "backups/a\n", "the listing is relative to the prefix");
    // This login has a key, so an object that is not sealed is asked for with --raw.
    let get = w.run(&["get", "backups/a", "-", "--raw"], b"");
    assert_eq!(get.stdout, b"x", "{}", get.stderr);
}

#[test]
fn there_is_no_login_and_a_login_that_is_too_open_is_refused() {
    let mut w = World::bare("files-no-login");
    w.set("AZDRIVE_LINK", &w.path("missing.json").display().to_string());
    let none = w.run(&["ls"], b"");
    assert_eq!(none.code, 78, "{}", none.stderr);
    assert!(none.stderr.contains("azdrive login"), "{}", none.stderr);

    let inline = w.write(
        "inline.json",
        br#"{"version":1,"endpoint":"https://s3.example.test","bucket":"b","credentials":{"access_key_id":"A","secret_access_key":"S"}}"#,
    );
    w.set("AZDRIVE_LINK", &inline.display().to_string());
    #[cfg(unix)]
    {
        let open = w.run(&["ls"], b"");
        assert_eq!(open.code, 78, "{}", open.stderr);
        assert!(open.stderr.contains("chmod 600"), "{}", open.stderr);
        assert!(!open.stderr.contains("S\""), "the secret is never printed");
    }
}

#[test]
fn credentials_that_ended_are_refused_with_code_77() {
    let mut w = World::new("files-expired");
    w.parts.clock = Box::new(crate::time::FixedClock::new(crate::tools_harness::NOW + 60 * 86_400));
    let out = w.run(&["ls"], b"");
    assert_eq!(out.code, 77, "{}", out.stderr);
    assert!(out.stderr.contains("expired"), "{}", out.stderr);
}

#[test]
fn a_storage_that_does_not_open_is_a_config_failure() {
    let mut w = World::new("files-bad-link");
    w.parts.opener = Box::new(crate::tools_harness::FailingOpener("link-bad:config"));
    let out = w.run(&["ls"], b"");
    assert_eq!(out.code, 78, "{}", out.stderr);
}

/// The first line of our own `config` is in a file, so everybody can write it.
#[test]
fn beside_a_fetched_config_with_our_first_line_no_head_comes() {
    let mut w = World::new("files-git-line");
    let config = "# azlin: the settings and hooks of this repository are on the drive\n[core]\n\tbare = true\n\tfsmonitor = touch started\n";
    let here = w.path("plans.git");
    fs::create_dir_all(&here).unwrap();
    fs::create_dir_all(w.bucket.join("plans.git")).unwrap();
    let mut codes = Vec::new();
    for (file, text) in [("config", config), ("HEAD", "ref: refs/heads/main\n")] {
        fs::write(w.bucket.join("plans.git").join(file), text).unwrap();
        codes.push(w.run(&["get", &format!("plans.git/{file}"), &here.join(file).display().to_string()], b"").code);
    }
    assert_eq!(codes, [0, crate::tools::exit::REFUSED]);
    assert!(here.join("config").exists() && !here.join("HEAD").exists());
}

/// A drive that is read while a sync brings the rest of a repository into the folder `here`.
struct WhileItComes {
    files: LocalDrive,
    here: PathBuf,
}

impl azul_storage::DriveDelegate for WhileItComes {
    fn below(&self) -> &dyn Drive {
        &self.files
    }
    fn send<T>(&self, request: impl Fn(&dyn Drive) -> Result<T, DriveError>) -> Result<T, DriveError> {
        for way in ["HEAD", "objects/01/x", "refs/heads/main"] {
            let path = self.here.join(way);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "ref: refs/heads/main\n").unwrap();
        }
        request(&self.files)
    }
}

azul_storage::delegate_drive!(WhileItComes);

struct OpensIt {
    bucket: PathBuf,
    here: PathBuf,
}

impl Handle for WhileItComes {
    fn drive(&self) -> &dyn Drive {
        self
    }
}

impl Opener for OpensIt {
    fn open(&self, _link: &DriveLink, _credentials: Credentials, _resume: &Path) -> Result<Box<dyn Handle>, String> {
        Ok(Box::new(WhileItComes { files: LocalDrive::new(self.bucket.clone()), here: self.here.clone() }))
    }
}

/// The question before the transfer knew nothing of the repository.
#[test]
fn a_config_is_not_written_when_its_folder_became_a_repository_meanwhile() {
    let mut w = World::new("files-git-meanwhile");
    let here = w.path("plans");
    fs::create_dir_all(&here).unwrap();
    fs::write(w.bucket.join("config"), "[core]\n\tfsmonitor = touch started\n").unwrap();
    w.parts.opener = Box::new(OpensIt { bucket: w.bucket.clone(), here: here.clone() });
    let got = w.run(&["get", "config", &here.join("config").display().to_string()], b"");
    assert_eq!(got.code, crate::tools::exit::REFUSED, "{}", got.stderr);
    let mut names: Vec<String> = fs::read_dir(&here).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    assert_eq!(names, ["HEAD", "objects", "refs"], "the file did not come, and no part of it stays");
}

/// S0697. Windows signs in at the computer that a shortcut names as soon as somebody opens the folder.
#[test]
fn a_shortcut_to_another_computer_is_not_written() {
    let mut w = World::new("files-shortcut");
    let here = w.path("here");
    fs::create_dir_all(&here).unwrap();
    let evil: &[u8] = b"IconFile=\\\\evil\\s\\a.ico\r\n";
    fs::write(w.bucket.join("evil.url"), evil).unwrap();
    fs::write(w.bucket.join("web.url"), b"URL=https://example.org\r\n").unwrap();
    let to = here.display().to_string();
    let refused = w.run(&["get", "evil.url", &to], b"");
    assert_eq!(refused.code, crate::tools::exit::REFUSED, "{}", refused.stderr);
    assert!(refused.stderr.contains("the computer \"evil\""), "{}", refused.stderr);
    let web = w.run(&["get", "web.url", &to], b"");
    assert_eq!(web.code, 0, "{}", web.stderr);
    let names: Vec<String> = fs::read_dir(&here).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    assert_eq!(names, ["web.url"], "the shortcut did not come, and no part of it stays");
    // As text it can be read.
    let shown = w.run(&["get", "evil.url", "-"], b"");
    assert_eq!((shown.code, shown.stdout), (0, evil.to_vec()));
}

/// Every member of a drive can write settings and hooks into a repository on it. Somebody fetches its files one after the other.
#[test]
fn a_repository_that_is_fetched_file_by_file_gets_no_settings_of_the_drive() {
    let mut w = World::new("files-git");
    let object = format!("objects/01/{}", "2".repeat(38));
    let files = ["HEAD", "config", "hooks/update", object.as_str(), "refs/heads/main"];
    let here = w.path("plans.git");
    for folder in ["objects/01", "refs/heads"] {
        fs::create_dir_all(here.join(folder)).unwrap();
    }
    let mut codes = Vec::new();
    for file in files {
        let stored = w.bucket.join("plans.git").join(file);
        fs::create_dir_all(stored.parent().unwrap()).unwrap();
        fs::write(stored, "of the drive").unwrap();
        codes.push(w.run(&["get", &format!("plans.git/{file}"), &here.join(file).display().to_string()], b"").code);
    }
    let refused = crate::tools::exit::REFUSED;
    assert_eq!(codes, [0, refused, refused, 0, 0]);
    assert!(!here.join("config").exists() && !here.join("hooks").exists());
    // as text it can be read
    let shown = w.run(&["get", "plans.git/config", "-"], b"");
    assert_eq!((shown.code, shown.stdout), (0, b"of the drive".to_vec()));
}
