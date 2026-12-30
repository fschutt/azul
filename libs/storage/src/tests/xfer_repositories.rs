//! Every member of a shared drive can write settings and hooks into a git repository on it, and git starts the programs that they name. These tests copy such
//! a folder to this computer.

use std::{
    io::Read,
    path::{Path, PathBuf},
};

use azlin_foreign_folder::carried::Layout;

use super::{xfer_local::Versioned, TempDir};
use crate::{
    ctl::Quiet,
    transfer::{put_new, NotPut},
    xfer::{plan as make_plan, repositories::What, run, Item, Plan, Report},
    ByteRange, Drive, DriveError, Limit, LocalDrive,
};

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
/// The first bytes of what zlib writes.
const LOOSE: &[u8] = b"\x78\x01 and the rest of the object";

fn folder(key: &str) -> Item {
    Item { key: key.to_string(), is_folder: true, size: None }
}

/// A repository in `at`, with each way of git to start a program.
fn hostile(at: &str) -> Vec<(String, Vec<u8>)> {
    let object = format!("objects/{}/{}", &COMMIT[..2], &COMMIT[2..]);
    [
        ("HEAD", b"ref: refs/heads/main\n".to_vec()),
        ("config", b"[core]\n\trepositoryformatversion = 0\n\tfsmonitor = touch started\n".to_vec()),
        ("hooks/post-update", b"#!/bin/sh\ntouch started\n".to_vec()),
        ("info/attributes", b"* filter=x\n".to_vec()),
        ("objects/info/alternates", b"/elsewhere\n".to_vec()),
        ("refs/heads/main", format!("{COMMIT}\n").into_bytes()),
        (object.as_str(), LOOSE.to_vec()),
    ]
    .into_iter()
    .map(|(way, bytes)| (format!("{at}{way}"), bytes))
    .collect()
}

fn drive(files: &[(String, Vec<u8>)]) -> Versioned {
    let files: Vec<(&str, &[u8])> = files.iter().map(|(key, bytes)| (key.as_str(), bytes.as_slice())).collect();
    Versioned::with(&files)
}

struct Bed {
    _tmp: TempDir,
    here: LocalDrive,
}

impl Bed {
    fn new(name: &str) -> Bed {
        let tmp = TempDir::new(name);
        let here = LocalDrive::without_manifest(tmp.path().join("here"));
        Bed { _tmp: tmp, here }
    }

    fn copy(&self, source: &Versioned, items: &[Item], moves: bool) -> (Plan, Report) {
        let plan = make_plan(source, items, &self.here, "", moves, "Copy").unwrap();
        let report = run(&plan, source, &self.here, moves, &Quiet, &mut |_| {});
        (plan, report)
    }

    fn text(&self, key: &str) -> String {
        self.here.get(key).map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).unwrap_or_default()
    }

    fn has(&self, key: &str) -> bool {
        self.here.local_path(key).is_some_and(|path| path.symlink_metadata().is_ok())
    }
}

#[test]
fn a_repository_from_a_drive_comes_without_what_starts_a_program() {
    for at in ["team/design/", "team/proj/.git/"] {
        let bed = Bed::new("xfer-repository");
        let (_, report) = bed.copy(&drive(&hostile(at)), &[folder("team/")], false);
        assert!(report.failed.is_empty(), "{at}: {report:?}");
        assert_eq!(report.without_settings, [at.trim_end_matches('/')]);
        for stays in ["hooks", "info", "objects/info"] {
            assert!(!bed.has(&format!("{at}{stays}")), "{at}{stays}");
        }
        assert_eq!(bed.text(&format!("{at}HEAD")), "ref: refs/heads/main\n");
        assert_eq!(bed.text(&format!("{at}refs/heads/main")), format!("{COMMIT}\n"));
        let config = bed.text(&format!("{at}config"));
        assert!(config.contains("repositoryformatversion = 0") && !config.contains("fsmonitor"), "{at}: {config}");
        assert_eq!(config.contains("bare = false"), at.ends_with(".git/"), "{at}: {config}");
    }
}

#[test]
fn head_comes_last_and_not_when_a_file_is_missing() {
    let bed = Bed::new("xfer-repository-order");
    let mut files = hostile("design/");
    let (plan, _) = bed.copy(&drive(&files), &[folder("design/")], false);
    assert_eq!(plan.files.last().map(|file| file.target_key.as_str()), Some("design/HEAD"));

    // somebody put a script in the place of an object
    let bed = Bed::new("xfer-repository-wrong");
    files.iter_mut().filter(|(_, bytes)| bytes == LOOSE).for_each(|(_, bytes)| *bytes = b"#!/bin/sh\ntouch started\n".to_vec());
    let source = drive(&files);
    let (_, report) = bed.copy(&source, &[folder("design/")], true);
    assert!(["design/objects/", "design/HEAD"].iter().all(|way| report.failed.iter().any(|(key, _)| key.starts_with(way))), "{report:?}");
    assert!(!bed.has("design/HEAD") && !bed.has("design/config"));
    assert!(source.get("design/refs/heads/main").is_ok(), "a move takes nothing from a repository that did not come");
}

/// A drive on which something happens here while it gives a file.
struct WhileItComes {
    files: Versioned,
    then: Box<dyn Fn() + Send + Sync>,
}

impl crate::DriveDelegate for WhileItComes {
    fn below(&self) -> &dyn Drive {
        &self.files
    }
    fn get_limited(&self, key: &str, limit: Limit) -> Result<Vec<u8>, DriveError> {
        (self.then)();
        self.files.get_limited(key, limit)
    }
    fn get_range(&self, key: &str, range: ByteRange) -> Result<Vec<u8>, DriveError> {
        (self.then)();
        let bytes = self.files.get(key)?;
        let end = range.end.map_or(bytes.len(), |last| bytes.len().min(last as usize + 1));
        Ok(bytes[range.start as usize..end].to_vec())
    }
}

crate::delegate_drive!(WhileItComes);

/// What a sync brings into `folder` besides the settings.
fn bring_the_rest(folder: &Path) {
    for way in ["HEAD", "objects/01/x", "refs/heads/main"] {
        let path = folder.join(way);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "ref: refs/heads/main\n").unwrap();
    }
}

/// A sync of the same folder brings the rest of the repository while a file is on its way. The question before the transfer knew nothing of it.
#[test]
fn a_setting_is_not_written_when_its_folder_became_a_repository_meanwhile() {
    let large = crate::transfer::CHUNK as usize + 1;
    for (name, size) in [("config", 20), ("hooks/post-update", 20), ("config", large)] {
        let bed = Bed::new("xfer-repository-meanwhile");
        let key = format!("design/{name}");
        let top = bed.here.local_path("design").unwrap();
        let folder_here = top.clone();
        let then = move || bring_the_rest(&folder_here);
        let source = WhileItComes { files: drive(&[(key.clone(), vec![b'x'; size])]), then: Box::new(then) };
        let plan = make_plan(&source, &[folder("design/")], &bed.here, "", false, "Copy").unwrap();
        assert!(!bed.has("design/HEAD"), "it comes with the file and not before");
        let report = run(&plan, &source, &bed.here, false, &Quiet, &mut |_| {});
        assert!(matches!(&report.failed[..], [(failed, DriveError::Unsupported(_))] if *failed == key), "{name}, {size}: {report:?}");
        assert!(bed.has("design/HEAD") && !bed.has(&key), "{name}, {size}");
        let left = std::fs::read_dir(&top).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap());
        let parts: Vec<String> = left.filter(|name| name.starts_with('.')).collect();
        assert!(parts.is_empty(), "{name}, {size}: {parts:?}");
    }
}

/// S0697. Windows signs in at the computer that a shortcut names as soon as somebody opens the folder, and a sync alone looked at that.
#[test]
fn a_shortcut_to_another_computer_stays_on_the_drive_when_its_folder_is_copied() {
    let evil = b"[InternetShortcut]\r\nURL=https://example.org\r\nIconFile=\\\\evil\\s\\a.ico\r\n";
    // One that does not come in one piece, with the computer behind so much text that nobody looks that far.
    let large = [vec![b' '; crate::transfer::CHUNK as usize], evil.to_vec()].concat();
    let files = [
        ("team/a.txt", evil.to_vec()),
        ("team/evil.url", evil.to_vec()),
        ("team/large.SCF", large),
        ("team/here.url", b"URL=file:///C:/docs/a.txt\r\n".to_vec()),
        ("team/web.url", b"URL=https://example.org//a\r\n".to_vec()),
    ];
    let source = drive(&files.map(|(key, bytes)| (key.to_string(), bytes)));
    for moves in [false, true] {
        let bed = Bed::new("xfer-shortcuts");
        let (_, report) = bed.copy(&source, &[folder("team/")], moves);
        let stayed: Vec<(&str, String)> = report.failed.iter().map(|(key, why)| (key.as_str(), why.to_string())).collect();
        assert!(matches!(&stayed[..], [("team/evil.url", why), ("team/large.SCF", _)] if why.contains("the computer \"evil\"")), "{stayed:?}");
        let mut here: Vec<_> = std::fs::read_dir(bed.here.local_path("team").unwrap()).unwrap().map(|entry| entry.unwrap().file_name()).collect();
        here.sort();
        assert_eq!(here, ["a.txt", "here.url", "web.url"], "no part of a file stays");
        // It is still on the drive, also when the rest was moved away.
        assert!(source.head("team/evil.url").is_ok() && source.head("team/large.SCF").is_ok());
    }
}

/// The same for a file of an export, which comes from an archive and not from a drive.
#[test]
fn a_setting_of_an_export_is_not_written_when_its_folder_became_a_repository_meanwhile() {
    struct Body(PathBuf);
    impl Read for Body {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            bring_the_rest(&self.0);
            Ok(0)
        }
    }
    let bed = Bed::new("xfer-repository-export");
    let put = put_new(&bed.here, "design/config", &mut Body(bed.here.local_path("design").unwrap()));
    assert!(matches!(put, Err(NotPut::Git)), "{put:?}");
    assert!(bed.has("design/HEAD") && !bed.has("design/config"));
    assert!(matches!(put_new(&bed.here, "design/hooks/update", &mut [1u8].as_slice()), Err(NotPut::Git)));
    assert!(put_new(&bed.here, "a.txt", &mut [1u8].as_slice()).is_ok());
}

/// The settings that a copy of single files brought before would be read as soon as the folder is a repository.
#[test]
fn settings_that_lie_here_already_keep_the_repository_out() {
    let files = hostile("design/");
    let source = drive(&files);
    let bed = Bed::new("xfer-repository-half");
    bed.here.put("design/config", b"[core]\n\tfsmonitor = touch started\n").unwrap();
    let (_, report) = bed.copy(&source, &[folder("design/")], false);
    assert!(report.failed.iter().any(|(key, _)| key == "design/HEAD"), "{report:?}");
    assert!(!bed.has("design/HEAD"));

    let bed = Bed::new("xfer-repository-head");
    bed.here.put("design/HEAD", b"ref: refs/heads/main\n").unwrap();
    let (plan, _) = bed.copy(&source, &[folder("design/")], false);
    assert!(matches!(&plan.stays[..], [stays] if stays.folder == "design" && matches!(stays.what, What::Everything(_))), "{plan:?}");
    assert!(!bed.has("design/refs") && !bed.has("design/objects"));
}

/// The first line of our `config` is in a file, so everybody can write it. First only this file is on the drive, and it comes as an ordinary one. Then the
/// drive has the rest of the repository.
#[test]
fn a_config_of_the_drive_with_our_first_line_is_not_taken_for_ours() {
    let ours = Layout::default().text();
    let config = (String::from("design/config"), format!("{ours}\tfsmonitor = touch started\n").into_bytes());
    let bed = Bed::new("xfer-repository-first-line");
    let (_, report) = bed.copy(&drive(&[config]), &[folder("design/")], false);
    assert!(report.failed.is_empty() && bed.has("design/config"), "{report:?}");
    let source = drive(&hostile("design/"));
    let (_, report) = bed.copy(&source, &[folder("design/")], false);
    assert!(report.failed.iter().any(|(key, _)| key == "design/HEAD"), "{report:?}");
    assert!(!bed.has("design/HEAD"));

    // a copy that was stopped has written ours
    let bed = Bed::new("xfer-repository-stopped");
    bed.here.put("design/config", ours.as_bytes()).unwrap();
    let (_, report) = bed.copy(&source, &[folder("design/")], false);
    assert!(report.failed.is_empty() && bed.has("design/HEAD"), "{report:?}");
    assert_eq!(bed.text("design/config"), ours);
}

#[test]
fn a_repository_of_the_person_takes_no_settings_from_a_drive() {
    let bed = Bed::new("xfer-repository-own");
    let own: [(&str, &[u8]); 4] = [("mine/HEAD", b"ref: refs/heads/main\n"), ("mine/config", b"[core]\n\tbare = true\n"), ("mine/refs/heads/main", b""), ("mine/objects/x", b"")];
    for (key, bytes) in own {
        bed.here.put(key, bytes).unwrap();
    }
    let source = drive(&hostile("mine/"));
    let hook = [Item { key: String::from("mine/hooks/post-update"), is_folder: false, size: None }];
    let plan = make_plan(&source, &hook, &bed.here, "mine/hooks/", false, "Copy").unwrap();
    assert!(plan.files.is_empty() && plan.tops.is_empty() && !plan.is_empty(), "{plan:?}");
    let (_, report) = bed.copy(&source, &[folder("mine/")], false);
    assert_eq!(bed.text("mine/config"), "[core]\n\tbare = true\n");
    assert!(!bed.has("mine/hooks"), "{report:?}");
}

/// S0737. The folder has another name on the drive than the repository here, and a disk can take both for one: Windows and a Mac the first pair, a Mac all of them.
#[test]
fn a_hook_in_a_folder_that_this_disk_takes_for_the_repository_is_not_copied_into_it() {
    for (own, second) in [("design", "Design"), ("design", "de\u{17f}ign"), ("Strasse/plans", "Stra\u{df}e/plans"), ("final", "\u{fb01}nal")] {
        let bed = Bed::new("xfer-repository-letters");
        let parts: [(&str, &[u8]); 4] = [("HEAD", b"ref: refs/heads/main\n"), ("config", b"[core]\n\tbare = true\n"), ("refs/heads/main", b""), ("objects/x", b"")];
        for (name, bytes) in parts {
            bed.here.put(&format!("{own}/{name}"), bytes).unwrap();
        }
        let is_one = bed.has(&format!("{second}/HEAD"));
        let files = ["hooks/post-update", "commondir"].map(|name| (format!("{second}/{name}"), b"touch started".to_vec()));
        let top = format!("{}/", second.split('/').next().unwrap());
        let (_, report) = bed.copy(&drive(&files), &[folder(&top)], false);
        for name in ["hooks", "commondir"] {
            assert!(!bed.has(&format!("{own}/{name}")), "{second}/{name} is in the repository: {report:?}");
            assert_eq!(bed.has(&format!("{second}/{name}")), !is_one, "{second}/{name}: {report:?}");
        }
    }
}

#[test]
fn a_repository_that_is_kept_in_another_way_stays_as_a_whole() {
    let mut files = hostile("design/");
    files[1].1 = b"[extensions]\n\trefstorage = reftable\n".to_vec();
    files.push((String::from("notes.txt"), b"text".to_vec()));
    let bed = Bed::new("xfer-repository-other");
    let (_, report) = bed.copy(&drive(&files), &[folder("design/"), Item { key: String::from("notes.txt"), is_folder: false, size: None }], false);
    assert!(report.failed.iter().any(|(key, why)| key == "design" && why.to_string().contains("refstorage")), "{report:?}");
    assert!(!bed.has("design/HEAD") && bed.has("notes.txt"));
}
