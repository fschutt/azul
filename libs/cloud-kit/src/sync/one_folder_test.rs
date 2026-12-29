use azul_storage::{beneath::Root, testing::TempDir};

use super::*;
use crate::sync::{
    local::LocalFile,
    remote::{RemoteFile, RemoteFolder},
};

/// What a pass knows before its plan, and a folder on this disk.
struct Bed {
    folder: TempDir,
    scan: Scan,
    base: BTreeMap<String, BaseEntry>,
    base_folders: BTreeMap<String, BaseFolder>,
    remote: RemoteIndex,
}

impl Bed {
    /// The folder `here` lies on the disk. The drive has these files.
    fn new(here: &str, drive: &[&str]) -> Bed {
        let folder = TempDir::new("azcloud-one-folder");
        std::fs::create_dir_all(folder.path().join(here)).unwrap();
        let files = drive.iter().map(|key| (key.to_string(), RemoteFile::default())).collect();
        Bed { folder, scan: Scan::default(), base: BTreeMap::new(), base_folders: BTreeMap::new(), remote: RemoteIndex { files, ..RemoteIndex::empty() } }
    }

    fn scanned(mut self, folders: &[&str], files: &[&str]) -> Bed {
        self.scan.dirs = folders.iter().map(ToString::to_string).collect();
        self.scan.files = files.iter().map(|key| (key.to_string(), LocalFile::default())).collect();
        self
    }

    fn knows(mut self, files: &[&str]) -> Bed {
        self.base = files.iter().map(|key| (key.to_string(), BaseEntry::default())).collect();
        self
    }

    fn sides(&self) -> Sides<'_> {
        Sides { scan: &self.scan, base: &self.base, base_folders: &self.base_folders, remote: &self.remote }
    }

    fn found(&self) -> Vec<OtherName> {
        let tree = Root::open(self.folder.path()).unwrap();
        find(&names::ways(&tree), &names::Policy::here(names::Volume::default()), self.sides())
    }

    /// Whether this disk opens the folder that is here for the other name.
    fn opens(&self, other: &str) -> bool {
        self.folder.path().join(other).is_dir()
    }
}

fn other(asked: &str, here: &str) -> OtherName {
    OtherName { asked: asked.to_string(), here: Some(here.to_string()) }
}

/// The names of a folder that is here, and of a second one on the drive. A Mac has one folder for all of these, Windows for the first pair, and Linux for none.
const PAIRS: [(&str, &str); 6] = [
    ("Design", "design"),
    ("design", "de\u{17f}ign"),
    ("Strasse", "Stra\u{df}e"),
    ("Stra\u{df}e", "STRASSE"),
    ("final", "\u{fb01}nal"),
    ("i\u{307}stanbul", "\u{130}stanbul"),
];

#[test]
fn a_second_folder_of_the_drive_is_found_when_the_disk_takes_it_for_the_first_one() {
    for above in ["", "team/"] {
        for (here, second) in PAIRS {
            let (here, second) = (format!("{above}{here}"), format!("{above}{second}"));
            let drive = [format!("{here}/a.txt"), format!("{second}/b.txt"), format!("{second}/deeper/c.txt")];
            let bed = Bed::new(&here, &drive.each_ref().map(String::as_str)).scanned(&["team", here.as_str()], &[drive[0].as_str()]).knows(&[drive[0].as_str()]);
            let want = if bed.opens(&second) { vec![other(&second, &here)] } else { Vec::new() };
            assert_eq!(bed.found(), want, "{second:?} beside {here:?}");
            // the rules of this computer can leave the folder out, and it can be empty
            let bed = Bed::new(&here, &[drive[1].as_str()]);
            let want = if bed.opens(&second) { vec![other(&second, &here)] } else { Vec::new() };
            assert_eq!(bed.found(), want, "{second:?} beside {here:?}, which no scan and no pass knows");
        }
    }
}

/// `é` in the other Unicode form is the same name, and so is a folder that is not here at all.
#[test]
fn one_folder_in_two_unicode_forms_is_no_second_one() {
    let bed = Bed::new("cafe\u{301}", &["caf\u{e9}/a.txt", "new/b.txt"]);
    assert_eq!(bed.found(), Vec::new());
}

/// The person renames `Docs` to `docs` here. The drive has only the old name until the pass sends the new one.
#[test]
fn a_folder_that_the_person_gave_another_case_is_no_second_one() {
    let renamed = || Bed::new("docs", &["Docs/a.txt"]).scanned(&["docs"], &["docs/a.txt"]);
    assert_eq!(renamed().knows(&["Docs/a.txt"]).found(), Vec::new());
    if renamed().opens("Docs") {
        assert_eq!(renamed().found(), [other("Docs", "docs")], "no pass knew it, so it is not this person's folder");
        let mut both = renamed().knows(&["Docs/a.txt"]);
        both.remote.files.insert("docs/b.txt".to_string(), RemoteFile::default());
        assert_eq!(both.found(), [other("Docs", "docs")], "the drive has both");
    }
}

#[test]
fn nothing_of_the_second_folder_is_planned_and_each_file_has_a_line() {
    let second = "Stra\u{df}e";
    let mut bed = Bed::new("Strasse", &["Strasse/a.txt", "Stra\u{df}e/b.txt", "Stra\u{df}e/deep/c.txt", "Stra\u{df}ebahn.txt"]);
    for folder in ["Strasse", second, "Stra\u{df}e/deep"] {
        bed.remote.folders.insert(folder.to_string(), RemoteFolder::default());
    }
    let (mut frozen, mut report) = (BTreeSet::new(), SyncReport::default());
    frozen.insert("Stra\u{df}e/deep/c.txt".to_string());
    // a second time for the same folder says it once
    for _ in 0..2 {
        hold(&other(second, "Strasse"), bed.sides(), &mut frozen, &mut report);
    }
    let want = [second, "Stra\u{df}e/b.txt", "Stra\u{df}e/deep", "Stra\u{df}e/deep/c.txt"];
    assert_eq!(frozen, BTreeSet::from(want.map(String::from)));
    let told: Vec<_> = report.problems.iter().map(|problem| (problem.code, problem.key.as_str())).collect();
    assert_eq!(told, [(Code::NameCollision, "Stra\u{df}e/b.txt")], "the other file has another line already");
    assert!(report.problems[0].detail.contains("Strasse") && report.problems[0].detail.contains(second), "{}", report.problems[0].detail);
}

#[test]
fn an_empty_second_folder_has_a_line_too() {
    let mut bed = Bed::new("Strasse", &[]);
    bed.remote.folders.insert("Stra\u{df}e".to_string(), RemoteFolder::default());
    let (mut frozen, mut report) = (BTreeSet::new(), SyncReport::default());
    for _ in 0..2 {
        hold(&other("Stra\u{df}e", "Strasse"), bed.sides(), &mut frozen, &mut report);
    }
    let told: Vec<_> = report.problems.iter().map(|problem| (problem.code, problem.key.as_str())).collect();
    assert_eq!(told, [(Code::NameCollision, "Stra\u{df}e")]);
}

/// An earlier version wrote the files of both folders into one. What came from the second folder is no new file of the first one, and a file of the person is.
#[test]
fn what_came_from_the_second_folder_does_not_go_up_under_the_first_name() {
    let mut bed = Bed::new("Strasse", &["Strasse/a.txt", "Stra\u{df}e/b.txt", "Stra\u{df}e/cloud.txt"])
        .scanned(&["Strasse", "Strasse/deep", "Strasse/mine"], &["Strasse/a.txt", "Strasse/b.txt", "Strasse/cloud.txt", "Strasse/new.txt"])
        .knows(&["Strasse/a.txt", "Stra\u{df}e/b.txt", "Stra\u{df}e/cloud.txt"]);
    // no pass brought this one, so the file with its name here is the person's
    bed.base.get_mut("Stra\u{df}e/cloud.txt").unwrap().cloud_only = true;
    for folder in ["Strasse", "Stra\u{df}e", "Stra\u{df}e/deep"] {
        bed.base_folders.insert(folder.to_string(), BaseFolder::default());
    }
    let (mut frozen, mut report) = (BTreeSet::new(), SyncReport::default());
    hold(&other("Stra\u{df}e", "Strasse"), bed.sides(), &mut frozen, &mut report);
    let of_the_first: Vec<&str> = frozen.iter().map(String::as_str).filter(|key| key.starts_with("Strasse")).collect();
    assert_eq!(of_the_first, ["Strasse/b.txt", "Strasse/deep"]);
}
