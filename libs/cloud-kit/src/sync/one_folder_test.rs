use azul_storage::{beneath::Root, testing::TempDir};

use super::*;
use crate::sync::{
    local::{LocalFile, Why},
    remote::{RemoteFile, RemoteFolder},
    FolderTombstone, Tombstone,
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
        Sides { scan: &self.scan, base: &self.base, base_folders: &self.base_folders, remote: &self.remote, is_backup: false }
    }

    fn found(&self) -> Vec<OtherName> {
        let tree = Root::open(self.folder.path()).unwrap();
        find(&names::ways(&tree), &names::Policy::here(names::Volume::default()), self.sides())
    }

    fn follow(&mut self, disk: Disk) -> Followed {
        let tree = Root::open(self.folder.path()).unwrap();
        let mut index = LocalIndex::new(self.folder.path(), "", "");
        (index.files, index.folders) = (std::mem::take(&mut self.base), std::mem::take(&mut self.base_folders));
        let done = follow(&tree, &names::Policy::here(names::Volume::default()), disk, &mut index, &mut self.scan, &self.remote);
        (self.base, self.base_folders) = (index.files, index.folders);
        done
    }

    /// The names in the folder `above` of this disk.
    fn listed(&self, above: &str) -> Vec<String> {
        let entries = std::fs::read_dir(self.folder.path().join(above)).unwrap();
        entries.map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect()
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
    assert!(report.problems.iter().any(|problem| problem.key == "Strasse/b.txt" && problem.detail.contains("stays here")), "{:?}", report.problems);
}

/// Another program renames `Strasse` to `Straße` on the drive, one file after the other. A pass in the middle finds both folders there.
#[test]
fn a_file_that_went_over_to_the_second_folder_is_not_deleted_here() {
    let mut bed = Bed::new("Strasse", &["Strasse/a.txt", "Stra\u{df}e/b.txt", "Stra\u{df}e/mine.txt"])
        .scanned(&["Strasse"], &["Strasse/a.txt", "Strasse/b.txt", "Strasse/gone.txt", "Strasse/mine.txt"])
        .knows(&["Strasse/a.txt", "Strasse/b.txt", "Strasse/gone.txt", "Strasse/mine.txt", "Strasse/cloud.txt"]);
    bed.remote.files.insert("Stra\u{df}e/cloud.txt".to_string(), RemoteFile::default());
    bed.base.get_mut("Strasse/cloud.txt").unwrap().cloud_only = true;
    bed.scan.files.get_mut("Strasse/mine.txt").unwrap().hash = "changed here".to_string();
    let of_the_first = |sides: Sides<'_>| {
        let mut frozen = BTreeSet::new();
        hold(&other("Stra\u{df}e", "Strasse"), sides, &mut frozen, &mut SyncReport::default());
        frozen.into_iter().filter(|key| key.starts_with("Strasse")).collect::<Vec<_>>()
    };
    assert_eq!(of_the_first(bed.sides()), ["Strasse/b.txt", "Strasse/cloud.txt"], "the change goes up, and a file that is gone is gone");
    assert!(of_the_first(Sides { is_backup: true, ..bed.sides() }).is_empty(), "a backup sends what is here");
}

/// The letters that the drive can change, besides those of [`PAIRS`].
const FORMS: [(&str, &str); 3] = [("Photos", "photos"), ("B\u{fc}cher", "Bu\u{308}cher"), ("Bu\u{308}cher", "b\u{fc}cher")];

/// On every disk: one that keeps `Photos` and `photos` apart has the folder under the old name too.
#[test]
fn a_folder_gets_the_letters_that_the_drive_has_for_it() {
    for (was, now) in PAIRS.into_iter().chain(FORMS) {
        let key = |folder: &str, file: &str| format!("team/{folder}/{file}");
        let (old, new) = ([key(was, "a.txt"), key(was, "Sub/b.txt")], [key(now, "a.txt"), key(now, "sub/b.txt")]);
        let (team, old_folder, old_sub) = ("team", format!("team/{was}"), format!("team/{was}/Sub"));
        let mut bed = Bed::new(&old_sub, &new.each_ref().map(String::as_str))
            .scanned(&[team, &old_folder, &old_sub], &old.each_ref().map(String::as_str))
            .knows(&old.each_ref().map(String::as_str));
        bed.remote.folders.insert(format!("team/{now}"), RemoteFolder { id: "new".to_string(), ..RemoteFolder::default() });
        bed.base_folders.insert(old_folder.clone(), BaseFolder { id: "old".to_string(), ..BaseFolder::default() });
        let done = bed.follow(Disk::Changes);
        assert!(done.waiting.is_empty(), "{was:?} to {now:?}: {:?}", done.waiting);
        // the folder inside has other letters too
        let moved = [(old_folder, format!("team/{now}")), (key(now, "Sub"), key(now, "sub"))];
        assert_eq!(done.moved, moved);
        assert_eq!(done.names, moved);
        assert_eq!(bed.scan.files.keys().chain(bed.base.keys()).collect::<Vec<_>>(), new.iter().chain(&new).collect::<Vec<_>>());
        assert_eq!(bed.base_folders[&format!("team/{now}")].id, "new", "the id of the drive");
        assert_eq!((bed.listed("team"), bed.listed(&format!("team/{now}"))), (vec![now.to_string()], vec!["sub".to_string()]));
        assert!(bed.follow(Disk::Changes).names.is_empty(), "a second time there is no work");
    }
}

/// A program renames the files one after the other, and a pass in the middle has brought one of them to its new name already.
#[test]
fn a_folder_follows_when_the_last_file_of_the_old_name_is_gone() {
    for (was, now) in [("Photos", "photos"), ("B\u{fc}cher", "Bu\u{308}cher")] {
        let (a, b) = (format!("{was}/a.txt"), format!("{was}/b.txt"));
        let new = [format!("{now}/a.txt"), format!("{now}/b.txt")];
        let mut bed = Bed::new(was, &new.each_ref().map(String::as_str)).scanned(&[was], &[&a, &b]).knows(&[&new[0], &b]);
        if bed.opens(now) {
            assert_eq!(bed.follow(Disk::Changes).moved, [(was.to_string(), now.to_string())]);
            assert_eq!(bed.base.into_keys().collect::<Vec<_>>(), new);
        }
    }
}

/// What a pass finds of a file.
#[derive(Clone, Copy, Debug)]
enum Here {
    Bytes(&'static str),
    /// The person saved it moments ago, or an app has it locked.
    Unread,
    Gone,
}

/// The drive had folders that this disk takes for one, each with a file `a.txt`, and one of them is left. The entry that stays says which version the file here
/// comes from. When it says the wrong one, a change that the person made goes up over the other file, or a file that they deleted here takes the other one with it.
#[test]
fn a_file_that_can_come_from_either_of_two_folders_has_no_entry() {
    let cases = [
        (Here::Bytes("the first"), Some("the first")),
        (Here::Bytes("the second"), Some("the second")),
        (Here::Bytes("changed here"), None),
        (Here::Unread, None),
        (Here::Gone, None),
    ];
    for (was, now) in PAIRS.into_iter().chain(FORMS) {
        for (here, known) in cases {
            let (first, second) = (format!("{was}/a.txt"), format!("{now}/a.txt"));
            let mut bed = Bed::new(was, &[&second]).scanned(&[was], &[&first]).knows(&[&first, &second]);
            if !bed.opens(now) {
                continue;
            }
            bed.base.get_mut(&first).unwrap().hash = "the first".to_string();
            bed.base.get_mut(&second).unwrap().hash = "the second".to_string();
            match here {
                Here::Bytes(hash) => bed.scan.files.get_mut(&first).unwrap().hash = hash.to_string(),
                Here::Unread | Here::Gone => bed.scan.files.clear(),
            }
            if matches!(here, Here::Unread) {
                bed.scan.unknown = [(first.clone(), Why::Settling)].into();
            }
            assert_eq!(bed.follow(Disk::Changes).moved, [(was.to_string(), now.to_string())]);
            assert_eq!(bed.base.get(&second).map(|entry| entry.hash.as_str()), known, "{was:?} to {now:?}, {here:?}");
            assert_eq!(bed.base.len(), known.iter().len());
        }
    }
}

/// The file of the folder that is left lies only on the drive, and the person deleted the other one here.
#[test]
fn a_file_that_lies_only_on_the_drive_keeps_its_entry() {
    let mut bed = Bed::new("Photos", &["photos/a.txt"]).scanned(&["Photos"], &[]).knows(&["Photos/a.txt", "photos/a.txt"]);
    if bed.opens("photos") {
        bed.base.get_mut("photos/a.txt").unwrap().cloud_only = true;
        assert_eq!(bed.follow(Disk::Changes).moved, [("Photos".to_string(), "photos".to_string())]);
        assert!(bed.base.len() == 1 && bed.base["photos/a.txt"].cloud_only, "{:?}", bed.base);
    }
}

#[test]
fn of_three_folders_the_file_has_no_entry_either() {
    let names = ["PHOTOS/a.txt", "Photos/a.txt", "photos/a.txt"];
    let mut bed = Bed::new("PHOTOS", &["photos/a.txt"]).scanned(&["PHOTOS"], &["PHOTOS/a.txt"]).knows(&names);
    if bed.opens("photos") {
        for (name, entry) in &mut bed.base {
            entry.hash.clone_from(name);
        }
        bed.scan.files.get_mut("PHOTOS/a.txt").unwrap().hash = "changed here".to_string();
        assert_eq!(bed.follow(Disk::Changes).names.len(), 2);
        assert!(bed.base.is_empty(), "{:?}", bed.base);
    }
}

/// A pass stopped after it renamed the folder, and before it saved its state.
#[test]
fn a_state_with_the_old_letters_follows_the_folder_that_has_the_new_ones() {
    let mut bed = Bed::new("photos", &["photos/a.txt"]).scanned(&["photos"], &["photos/a.txt"]).knows(&["Photos/a.txt"]);
    let done = bed.follow(Disk::Changes);
    assert_eq!((done.names, done.moved), (vec![("Photos".to_string(), "photos".to_string())], Vec::new()));
    assert_eq!(bed.base.into_keys().collect::<Vec<_>>(), ["photos/a.txt"]);
}

#[test]
fn a_dry_run_changes_only_what_it_knows() {
    let mut bed = Bed::new("Photos", &["photos/a.txt"]).scanned(&["Photos"], &["Photos/a.txt"]).knows(&["Photos/a.txt"]);
    assert_eq!(bed.follow(Disk::Stays).moved, [("Photos".to_string(), "photos".to_string())]);
    assert_eq!(bed.scan.files.keys().chain(bed.base.keys()).collect::<Vec<_>>(), ["photos/a.txt", "photos/a.txt"]);
    assert_eq!(bed.listed(""), ["Photos"]);
}

/// Where nobody can say which folder it is, or it is not the drive that renamed it, nothing gets another name.
#[test]
fn a_folder_that_was_not_renamed_on_the_drive_keeps_its_letters() {
    let stays = |bed: Bed, why: &str| {
        let mut bed = bed;
        let before = bed.listed("");
        let done = bed.follow(Disk::Changes);
        assert!(done.names.is_empty() && done.moved.is_empty() && done.waiting.is_empty(), "{why}: {done:?}");
        assert_eq!(bed.listed(""), before, "{why}");
    };
    let here = |name: &str, drive: &[&str]| Bed::new(name, drive).scanned(&[name], &[&format!("{name}/a.txt")]);
    stays(here("docs", &["Docs/a.txt"]).knows(&["Docs/a.txt"]), "the person renamed it here");
    stays(here("Photos", &["photos/a.txt"]), "no pass knew it");
    stays(here("Photos", &["Photos/a.txt", "photos/b.txt"]).knows(&["Photos/a.txt"]), "the drive has both");
    stays(here("Photos", &["photos/a.txt", "PHOTOS/a.txt"]).knows(&["Photos/a.txt"]), "the drive has two new ones");
    stays(here("Photos", &["Pictures/a.txt"]).knows(&["Photos/a.txt"]), "other letters");
    stays(Bed::new("Photos", &["photos/a.txt"]).knows(&["Photos/a.txt"]), "the rules of this computer leave it out");
    let both = here("Photos", &["photos/b.txt"]).knows(&["Photos/a.txt", "photos/b.txt"]);
    if !both.opens("photos") {
        stays(both, "two folders on this disk, and one was deleted on the drive");
    }
}

/// The folder would become the hooks of a repository. So it keeps its name, and a pass leaves everything in it as it is, here and on the drive.
#[test]
fn a_folder_that_cannot_have_its_new_letters_waits_with_a_line() {
    let mut bed = Bed::new("site/Hooks", &["site/HEAD", "site/hooks/a.txt"])
        .scanned(&["site", "site/Hooks"], &["site/HEAD", "site/Hooks/a.txt", "site/Hooks/new.txt"])
        .knows(&["site/HEAD", "site/Hooks/a.txt", "site/Hooks/deleted.txt"]);
    std::fs::write(bed.folder.path().join("site/HEAD"), "ref: refs/heads/main\n").unwrap();
    let done = bed.follow(Disk::Changes);
    assert!(done.names.is_empty() && done.moved.is_empty(), "{done:?}");
    let [waiting] = &done.waiting[..] else { panic!("{done:?}") };
    let (mut frozen, mut report) = (BTreeSet::new(), SyncReport::default());
    wait(waiting, bed.sides(), &mut frozen, &mut report);
    let all = ["site/Hooks", "site/Hooks/a.txt", "site/Hooks/deleted.txt", "site/Hooks/new.txt", "site/hooks", "site/hooks/a.txt"];
    assert_eq!(frozen, BTreeSet::from(all.map(String::from)));
    let [line] = &report.problems[..] else { panic!("{:?}", report.problems) };
    assert_eq!((line.code, line.key.as_str()), (Code::RepositoryHeld, "site/hooks"));
    assert!(line.detail.contains("site/Hooks") && line.detail.contains("could not be renamed here"), "{}", line.detail);
    assert_eq!(bed.listed("site").into_iter().collect::<BTreeSet<_>>(), BTreeSet::from(["HEAD".to_string(), "Hooks".to_string()]));
}

#[test]
fn what_was_deleted_in_a_renamed_folder_is_deleted_under_its_new_name_too() {
    let mut remote = RemoteIndex::empty();
    remote.files.insert("photos/back.txt".to_string(), RemoteFile::default());
    let deleted = |id: &str| FolderTombstone { id: id.to_string(), gen: 1, at: 1, device: String::new() };
    for name in ["Photos/old.txt", "Photos/back.txt", "Photosynthesis.txt"] {
        remote.deleted.insert(name.to_string(), Tombstone { hash: String::new(), gen: 1, at: 1, device: String::new(), confirmed: false });
    }
    remote.deleted_folders.insert("Photos/empty".to_string(), deleted("empty"));
    deleted_under_new_name(&[("Photos".to_string(), "photos".to_string())], &mut remote);
    assert_eq!(remote.deleted.keys().collect::<Vec<_>>(), ["Photos/back.txt", "Photos/old.txt", "Photosynthesis.txt", "photos/old.txt"]);
    assert_eq!(remote.deleted_folders.keys().collect::<Vec<_>>(), ["Photos/empty", "photos/empty"]);
}
